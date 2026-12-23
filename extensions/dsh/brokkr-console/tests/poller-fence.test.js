// The journal fence: a result publishes only while the journal it was read
// from is still the one its realm names, whatever the world's shape. A map
// moved, vanished or appeared while a read was in flight makes that read
// unlabelable. The fixtures these tests share live in tests/support/poller.js.
import assert from 'node:assert/strict'
import { mkdtempSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

import { brokkrOf } from '../lib/host/brokkr.js'
import { FLEET_WINDOW } from '../lib/host/config.js'
import { pollerOf } from '../lib/host/poller.js'
import { ONE_HEARTH, VIEW_VERSION } from '../lib/host/readouts.js'
import { buttons, findAll, mountClient, textOf } from './support/client.js'
import { attached, heard, oneRow, peer, realmsDoc, realmsMap, runOf, runningOf, runningRead, windowOf } from './support/poller.js'
import { analyticsDoc, commandOf, json, row, runViewDoc, stubBrokkr } from './support/world.js'

test('chief F4: changing a realm journal discards pages read from its old journal', async () => {
  const names = ['alpha', 'beta']
  const realmsWith = (journal) => ({
    journal: './.forge/forge.db',
    map: './realms.json',
    realms: names.map((name) => ({ default_branch: 'main', head: '0000000', journal: name === 'alpha' ? journal : `/hearths/${name}/forge.db`, name, path: `../${name}` })),
  })
  const cursor = 'needs-you:1:alpha-run-0000'
  const oldFirst = windowOf([runOf('alpha', 0)], cursor)
  const oldOnly = windowOf([runOf('alpha', 1)], null)
  const newFirst = windowOf([runOf('alpha', 2)], cursor)
  const beta = windowOf([runOf('beta', 0)], null)
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(realmsWith('/hearths/alpha/forge.db')), json(realmsWith('/hearths/alpha/forge.db')), json(realmsWith('/hearths/alpha/forge.db')), json(realmsWith('/hearths/alpha-new/forge.db'))] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(oldFirst), json(oldOnly)] },
    { match: ['runs', '--db=/hearths/alpha-new/forge.db'], responses: [json(newFirst)] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(beta)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const host = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  host.sent.length = 0
  host.receive({ type: 'more', realm: 'alpha' })
  const more = await heard(host)
  assert.ok(more.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs.some((row) => row.run_id === 'alpha-run-0001'))

  const readings = []
  host.sent.length = 0
  await poller.tick()
  readings.push((await heard(host)).fleet)
  // The second poll need not push an unchanged fleet; a watch reads the state it settled on.
  host.sent.length = 0
  await poller.tick()
  host.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: null })
  readings.push((await heard(host)).fleet)
  for (const fleet of readings) {
    const alpha = fleet.hearths.find((hearth) => hearth.realm === 'alpha')
    assert.deepEqual(alpha.runs.map((row) => row.run_id), ['alpha-run-0002'])
    assert.equal(alpha.next, cursor)
  }

  const painted = mountClient('main')
  painted.push({ type: 'snapshot', ask: false, fleet: readings.at(-1), overview: null, run: null })
  buttons(painted.tree()).find((button) => textOf(button).startsWith('alpha')).props.onClick()
  const runs = findAll(painted.tree(), (node) => node.props['aria-label'] === 'Runs')[0]
  assert.ok(buttons(runs).some((button) => textOf(button) === 'Show more runs'))
})

test('review M4: an inspect from a replaced journal publishes nothing', async () => {
  const runId = 'alpha-run-0000'
  const rowAt = (seq) => ({ ...row({ run_id: runId, title: 'alpha run 0', feature: 'alpha run 0' }), seq })
  const oldPage = windowOf([rowAt(12)], null)
  const newPage = windowOf([rowAt(25)], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const world = (journal) => realmsMap(journal)
  const oldRead = runViewDoc({ seq: 12 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(oldPage)] },
    { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] },
    { match: ['runs', 'inspect'], responses: [{ ...json(oldRead), sleep_ms: 700 }, json(newRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  for (let waited = 0; inspections() === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the old journal’s inspect did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  for (let waited = 0; client.sent.length === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the new journal’s snapshot did not arrive within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 900))

  assert.equal(client.sent.length, 1, 'the obsolete snapshot paints nothing')
  const [snapshot] = client.sent
  const alpha = snapshot.fleet.hearths.find((hearth) => hearth.realm === 'alpha')
  assert.deepEqual([alpha.journal, alpha.runs[0].seq, snapshot.run.view.summary.seq], ['/hearths/alpha/new.db', 25, 25])
})

test('review M4: a delayed run-row read from a replaced journal paints no snapshot', async () => {
  const watched = { ...runOf('alpha', 0), seq: 12 }
  const oldPage = windowOf([watched], null)
  const newPage = windowOf([{ ...watched, seq: 25 }], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const world = (journal) => realmsMap(journal)
  const oldRead = runViewDoc({ seq: 13 })
  oldRead.summary = { ...oldRead.summary, run_id: watched.run_id }
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: watched.run_id }
  const brokkr = stubBrokkr([
    { match: ['runs', `--run=${watched.run_id}`], responses: [{ ...json(oneRow({ ...watched, seq: 13 })), sleep_ms: 700 }] },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(oldPage)] },
    { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] },
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
    { match: ['runs', 'inspect'], responses: [json(oldRead), json(newRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: watched.run_id } })
  const started = () => brokkr.calls().some((argv) => commandOf(argv) === 'runs' && argv.includes(`--run=${watched.run_id}`))
  for (let waited = 0; !started(); waited += 10) {
    assert.ok(waited < 10_000, 'the old journal’s run-row read did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // The realm moves to a new journal while the old row is still held open.
  client.sent.length = 0
  await poller.tick()
  const moved = client.sent.find((message) => message.type === 'run')
  assert.equal(moved?.run.view.summary.seq, 25, 'the current journal’s read reaches the client')

  await new Promise((wake) => setTimeout(wake, 900))
  assert.deepEqual(client.sent.filter((message) => message.type === 'snapshot'), [], 'the obsolete snapshot paints nothing')
  assert.deepEqual(client.sent.filter((message) => message.type === 'run' && message.run.view.summary.seq === 13), [], 'the old journal’s row never reaches the client')
})

test('review M4: a delayed first page cannot roll a repointed realm back', async () => {
  const oldPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const brokkr = stubBrokkr([
    { match: ['runs'], responses: [{ ...json(oldPage), sleep_ms: 700 }, json(newPage)] },
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db')), json(world('/hearths/alpha/new.db'))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const first = peer()
  first.receive = poller.attach(first)
  first.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: null })
  const pages = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs').length
  for (let waited = 0; pages() === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the old first page did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // A second client reads the realm after the journal moved, before the first
  // page read under the old journal lands.
  const second = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  assert.equal(second.sent[0].fleet.hearths[0].journal, '/hearths/alpha/new.db')
  await new Promise((wake) => setTimeout(wake, 900))
  assert.equal(first.sent.length, 1, 'the delayed page paints one snapshot, not a rollback')
  assert.deepEqual(first.sent[0].fleet.hearths.map((hearth) => [hearth.journal, hearth.runs[0].seq]), [['/hearths/alpha/new.db', 25]])
})

test('review M4: a Show more page from a replaced journal paints nothing', async () => {
  const cursor = 'needs-you:1:alpha-run-0000'
  const first = windowOf([{ ...runOf('alpha', 0), seq: 12 }], cursor)
  const second = windowOf([runOf('alpha', 1)], null)
  const fresh = windowOf([{ ...runOf('alpha', 2), seq: 25 }], cursor)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const brokkr = stubBrokkr([
    { match: ['runs'], responses: [json(first), { ...json(second), sleep_ms: 700 }, json(fresh)] },
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  client.sent.length = 0
  client.receive({ type: 'more', realm: 'alpha' })
  const reads = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs').length
  for (let waited = 0; reads() < 2; waited += 10) {
    assert.ok(waited < 10_000, 'the Show more page did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // The realm moves to a new journal with the same cursor while the old
  // journal’s page is still in flight.
  await poller.tick()
  client.sent.length = 0
  await new Promise((wake) => setTimeout(wake, 900))
  assert.deepEqual(client.sent, [], 'the replaced journal’s page paints nothing')
})

test('review M4: a poll’s queued update from a replaced journal reaches no client', async () => {
  const watched = runningOf('alpha', 0, 12)
  const other = runningOf('alpha', 1, 12)
  const oldPage = windowOf([watched, other], null)
  const newPage = windowOf([{ ...watched, seq: 25 }, other], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const world = (journal) => realmsMap(journal)
  const held = runningRead(12)
  held.summary = { ...held.summary, run_id: watched.run_id }
  const moved = runningRead(13)
  moved.summary = { ...moved.summary, run_id: watched.run_id }
  const late = runningRead(12)
  late.summary = { ...late.summary, run_id: other.run_id }
  const brokkr = stubBrokkr([
    { match: ['runs', `--run=${watched.run_id}`], responses: [json(oneRow({ ...watched, seq: 13 }))] },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(oldPage)] },
    { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] },
    {
      match: ['system', 'realms'],
      responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))],
    },
    { match: ['runs', 'inspect'], responses: [json(held), json(moved), { ...json(late), sleep_ms: 700 }] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: watched.run_id } })
  const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length

  // A poll queues the watched run's moved read, then waits on the other
  // first-page running run before it can send anything.
  const ticking = poller.tick()
  for (let waited = 0; inspections() < 3; waited += 10) {
    assert.ok(waited < 10_000, 'the poll’s second run did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  client.sent.length = 0

  // The realm moves to a new journal while the poll waits.
  const second = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  assert.equal(second.sent[0].fleet.hearths.find((hearth) => hearth.realm === 'alpha').journal, '/hearths/alpha/new.db')
  await ticking

  assert.deepEqual(client.sent.filter((message) => message.type === 'run'), [], 'the queued old-journal update reaches no client')
  assert.deepEqual(client.sent, [], 'a failed gate ends the tick, even for the newer fleet the poll was owed')
  // The newer fleet installed while the poll waited is owed to every client
  // by its install; the next successful gate repays it whole (R-2, ruling 5).
  await poller.tick()
  const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
  assert.equal(fleet?.hearths.find((hearth) => hearth.realm === 'alpha').journal, '/hearths/alpha/new.db', 'the next poll paints the current journal')
})

test('review M4: a newer watch drops the snapshot its older watch read', async () => {
  const oldPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const brokkr = stubBrokkr([
    { match: ['runs'], responses: [{ ...json(oldPage), sleep_ms: 700 }, json(newPage)] },
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db')), json(world('/hearths/alpha/new.db'))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: null })
  const pages = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs').length
  for (let waited = 0; pages() === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the old first page did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // The operator asks again before the first page lands: the newer watch is
  // the one that paints.
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: null })
  for (let waited = 0; client.sent.length === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the new journal’s snapshot did not arrive within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 900))
  assert.equal(client.sent.length, 1, 'the replaced watch paints one snapshot')
  assert.deepEqual(client.sent[0].fleet.hearths.map((hearth) => [hearth.journal, hearth.runs[0].seq]), [['/hearths/alpha/new.db', 25]])
})

test('review F1: a one-realm map names its realm journal, not the map’s world journal', async () => {
  const page = windowOf([runOf('alpha', 0)], null)
  const realms = {
    journal: './.forge/world.db',
    map: './realms.json',
    realms: [{ default_branch: 'main', head: '0000000', journal: '/hearths/alpha/realm.db', name: 'alpha', path: '../alpha' }],
  }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(realms)] },
    { match: ['runs'], responses: [json(page)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  assert.deepEqual(
    brokkr.calls().filter((argv) => commandOf(argv) === 'runs'),
    [['runs', '--json', '--db=/hearths/alpha/realm.db', `--limit=${FLEET_WINDOW}`]],
  )
  assert.equal(client.sent[0].fleet.hearths[0].journal, '/hearths/alpha/realm.db')
})

test('review F1: a one-realm map repointed before the inspect paints no snapshot from the old journal', async () => {
  const runId = 'alpha-run-0000'
  const oldPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: runId }
  const served = row({ run_id: runId, title: 'alpha run 0', feature: 'alpha run 0', seq: 25 })
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
    { match: ['runs', `--run=${runId}`], responses: [json(oneRow(served))] },
    { match: ['runs'], responses: [json(oldPage), json(newPage)] },
    { match: ['runs', 'inspect'], responses: [json(newRead), json(newRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  const calls = (verb) => brokkr.calls().filter((argv) => commandOf(argv) === verb).length
  for (let waited = 0; calls('runs inspect') === 0 || (calls('system realms') < 3 && client.sent.length === 0); waited += 10) {
    assert.ok(waited < 10_000, 'the old journal’s inspect and its map re-read did not finish within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 50))

  // The map moved before the inspect, so its new-journal view cannot be
  // painted under the old fleet: the snapshot is dropped whole.
  assert.deepEqual(client.sent, [], 'the repointed read paints nothing')
  await poller.tick()
  assert.equal(client.sent.filter((message) => message.type === 'snapshot').length, 0, 'no snapshot labels the old journal')
  const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
  assert.deepEqual(
    [fleet?.hearths[0].journal, fleet?.hearths[0].runs[0].seq],
    ['/hearths/alpha/new.db', 25],
    'the next poll paints the journal the run is now read from',
  )
})

test('review F1: a poll whose one-realm map moves while it reads paints nothing', async () => {
  const runId = 'alpha-run-0000'
  const oldPage = windowOf([{ ...runningOf('alpha', 0, 12) }], null)
  const movedPage = windowOf([{ ...runningOf('alpha', 0, 13) }], null)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const oldRead = runningRead(12)
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const movedRead = runningRead(13)
  movedRead.summary = { ...movedRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
    { match: ['runs'], responses: [json(oldPage), json(movedPage)] },
    { match: ['runs', 'inspect'], responses: [json(oldRead), { ...json(movedRead), sleep_ms: 500 }] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  client.sent.length = 0
  const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length

  // The poll reads a moved head, then the map moves while its inspect is in
  // flight: the poll's own page and runs are no longer labelable.
  const ticking = poller.tick()
  for (let waited = 0; inspections() < 2; waited += 10) {
    assert.ok(waited < 10_000, 'the poll’s inspect did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await ticking
  assert.deepEqual(client.sent, [], 'the moved map’s poll paints nothing')
})

test('review F1: a one-realm map repointed while a Show more page is in flight paints nothing', async () => {
  const cursor = 'needs-you:1:alpha-run-0000'
  const first = windowOf([{ ...runOf('alpha', 0), seq: 12 }], cursor)
  const second = windowOf([runOf('alpha', 1)], null)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const brokkr = stubBrokkr([
    { match: ['runs'], responses: [json(first), { ...json(second), sleep_ms: 500 }] },
    { match: ['system', 'realms'], responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  client.sent.length = 0
  client.receive({ type: 'more', realm: 'alpha' })
  const reads = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs').length
  for (let waited = 0; reads() < 2; waited += 10) {
    assert.ok(waited < 10_000, 'the Show more page did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // The map moves while the page is in flight; its rows cannot be appended
  // under the old journal, even though the cached fleet still names it.
  await new Promise((wake) => setTimeout(wake, 700))
  assert.deepEqual(client.sent, [], 'the moved map’s page paints nothing')
})

test('review F2: a replaced watch’s refused fleet read paints no error banner', async () => {
  const words = 'brokkr runs was refused: the journal could not be read'
  const page = windowOf([runOf('alpha', 0)], null)
  const brokkr = stubBrokkr([
    { match: ['runs'], responses: [{ stderr: words, code: 1, sleep_ms: 700 }, json(page)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: null })
  const reads = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs').length
  for (let waited = 0; reads() === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the refused fleet read did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // A newer watch answers while the older watch’s read is still refused.
  client.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: null })
  for (let waited = 0; client.sent.length === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the newer watch’s snapshot did not arrive within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 900))
  assert.deepEqual(client.sent.map((message) => message.type), ['snapshot'], 'the replaced watch paints no error beside it')
  assert.equal(client.sent[0].fleet.hearths[0].runs.length, 1)
})

test('review F2: a one-hearth world’s refused fleet read keeps its detail, not an error banner', async () => {
  const words = 'brokkr runs was refused: the journal could not be read'
  const brokkr = stubBrokkr([{ match: ['runs'], responses: [{ stderr: words, code: 1 }] }])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: ONE_HEARTH, run: null })
  assert.deepEqual(client.sent.map((message) => message.type), ['snapshot'])
  const hearth = client.sent[0].fleet.hearths[0]
  assert.deepEqual([hearth.realm, hearth.detail, hearth.runs.length, hearth.next], [ONE_HEARTH, words, 0, null])
})

test('review F3: an absence from a fleet this poll has replaced reaches no client', async () => {
  const goneId = 'alpha-run-0000'
  const slowId = 'alpha-run-0001'
  const gone = { ...runOf('alpha', 0), run_id: goneId, seq: 12 }
  const slow = runningOf('alpha', 1, 12)
  const page1 = windowOf([gone, slow], null)
  const page2 = windowOf([slow], null)
  const page3 = windowOf([{ ...gone, seq: 25 }, slow], null)
  const realms = {
    journal: './.forge/forge.db',
    map: './realms.json',
    realms: [{ default_branch: 'main', head: '0000000', journal: '/hearths/alpha/forge.db', name: 'alpha', path: '../alpha' }],
  }
  const goneRead = runViewDoc({ seq: 12 })
  goneRead.summary = { ...goneRead.summary, run_id: goneId }
  const slowRead = runningRead(13)
  slowRead.summary = { ...slowRead.summary, run_id: slowId }
  const servedSlow = runningOf('alpha', 1, 13)
  const brokkr = stubBrokkr([
    { match: ['runs', `--run=${slowId}`], responses: [json(oneRow(servedSlow))] },
    { match: ['runs'], responses: [json(page1), json(page2), json(page3)] },
    { match: ['system', 'realms'], responses: [json(realms)] },
    { match: ['runs', 'inspect'], responses: [json(goneRead), { ...json(slowRead), sleep_ms: 500 }, json(slowRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: goneId } })
  client.sent.length = 0
  const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length

  // This poll lists the run gone, then waits on the other running run.
  const ticking = poller.tick()
  for (let waited = 0; inspections() < 2; waited += 10) {
    assert.ok(waited < 10_000, 'the poll’s second run did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }

  // A second client’s snapshot installs a fleet that lists the run again
  // while the first poll is still deciding its absence.
  const second = await attached(poller, { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: slowId } })
  assert.ok(second.sent[0].fleet.hearths[0].runs.some((row) => row.run_id === goneId), 'the newer fleet lists the run')
  await ticking

  assert.deepEqual(client.sent.filter((message) => message.type === 'run' && message.run.listed === false), [], 'the stale absence reaches no client')
  const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
  assert.ok(fleet?.hearths[0].runs.some((row) => row.run_id === goneId), 'the fleet still lists the run')
})

test('review F1: a map repointed before the inspect publishes nothing in a two-hearth world as in a one-hearth one', async () => {
  const runId = 'alpha-run-0000'
  const world = (journal, names) => realmsMap(journal, names)
  const oldPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const oldRead = runViewDoc({ seq: 12 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: runId }

  for (const names of [['alpha'], ['alpha', 'beta']]) {
    const brokkr = stubBrokkr([
      {
        match: ['system', 'realms'],
        responses: [json(world('/hearths/alpha/old.db', names)), json(world('/hearths/alpha/old.db', names)), json(world('/hearths/alpha/new.db', names))],
      },
      { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(oldPage)] },
      { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
      ...(names.length === 2 ? [{ match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] }] : []),
      { match: ['runs', 'inspect'], responses: [{ ...json(oldRead), sleep_ms: 100 }, json(newRead)] },
    ])
    const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
    const client = peer()
    client.receive = poller.attach(client)
    const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length
    const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length
    client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
    for (let waited = 0; inspections() === 0; waited += 10) {
      assert.ok(waited < 10_000, 'the old journal’s inspect did not start within 10s')
      await new Promise((wake) => setTimeout(wake, 10))
    }
    await new Promise((wake) => setTimeout(wake, 300))

    // One hearth or two, the map moved under the inspect: nothing is painted.
    assert.deepEqual(client.sent, [], `the repointed ${names.length}-hearth map paints nothing`)
    assert.ok(realms() >= 3, `the map is re-read after the read (${realms()} realms reads)`)

    client.sent.length = 0
    await poller.tick()
    const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
    const alpha = fleet?.hearths.find((hearth) => hearth.realm === 'alpha')
    assert.deepEqual([alpha?.journal, alpha?.runs[0].seq], ['/hearths/alpha/new.db', 25], 'the next poll reads the journal the map now names')
  }
})

test('review F1: a map appearing after a no-map fleet read drops the inspect, and the next poll reads the world whole', async () => {
  const runId = 'alpha-run-0000'
  // The no-map listing names no journal: its row is all the console has.
  const oldPage = { view_version: VIEW_VERSION, runs: [{ ...runOf('alpha', 0), seq: 25 }], count: 1 }
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const world = {
    journal: './.forge/forge.db',
    map: './realms.json',
    realms: [{ default_branch: 'main', head: '0000000', journal: '/hearths/alpha/new.db', name: 'alpha', path: '../alpha' }],
  }
  const refused = { stderr: 'brokkr system realms was refused: this workspace names no realms map', code: 1 }
  const oldRead = runViewDoc({ seq: 12 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [refused, refused, json(world)] },
    { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
    { match: ['runs'], responses: [json(oldPage)] },
    { match: ['runs', 'inspect'], responses: [{ ...json(oldRead), sleep_ms: 100 }, json(newRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  const inspections = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs inspect').length
  const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length
  client.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } })
  for (let waited = 0; inspections() === 0; waited += 10) {
    assert.ok(waited < 10_000, 'the no-map world’s inspect did not start within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 300))

  // The fleet came from the default journal and the inspect from the map's:
  // the map appeared, so neither is labelable and nothing is painted.
  assert.deepEqual(client.sent, [], 'the appearing map paints no snapshot')
  assert.ok(realms() >= 3, `the map is re-read after the read (${realms()} realms reads)`)

  client.sent.length = 0
  await poller.tick()
  const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
  const alpha = fleet?.hearths.find((hearth) => hearth.realm === 'alpha')
  assert.deepEqual([alpha?.journal, alpha?.runs[0].seq], ['/hearths/alpha/new.db', 25], 'the next poll reads the new world whole')
})

test('review residual F1-A: a dropped one-run row fence withholds the snapshot in a one- and a two-hearth world', async () => {
  const runId = 'alpha-run-0000'
  const world = (journal, names) => realmsMap(journal, names)
  const oldPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const newPage = windowOf([{ ...runOf('alpha', 0), seq: 25 }], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const oldRead = runViewDoc({ seq: 13 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const newRead = runViewDoc({ seq: 25 })
  newRead.summary = { ...newRead.summary, run_id: runId }

  for (const names of [['alpha'], ['alpha', 'beta']]) {
    const brokkr = stubBrokkr([
      {
        match: ['system', 'realms'],
        responses: [
          json(world('/hearths/alpha/old.db', names)),
          json(world('/hearths/alpha/old.db', names)),
          json(world('/hearths/alpha/old.db', names)),
          json(world('/hearths/alpha/new.db', names)),
        ],
      },
      { match: ['runs', `--run=${runId}`], responses: [json(oneRow({ ...runOf('alpha', 0), seq: 13 }))] },
      { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(oldPage)] },
      { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(newPage)] },
      ...(names.length === 2 ? [{ match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] }] : []),
      { match: ['runs', 'inspect'], responses: [json(oldRead), json(newRead)] },
    ])
    const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
    const client = peer()
    client.receive = poller.attach(client)
    const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length
    const rows = () => brokkr.calls().filter((argv) => commandOf(argv) === 'runs' && argv.includes(`--run=${runId}`)).length
    client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
    for (let waited = 0; rows() === 0 || realms() < 4; waited += 10) {
      assert.ok(waited < 10_000, 'the row read and its map re-read did not finish within 10s')
      await new Promise((wake) => setTimeout(wake, 10))
    }
    await new Promise((wake) => setTimeout(wake, 100))

    // The row's own journal re-read finds the map moved: the whole snapshot
    // is withheld, though the fleet and the inspect read were still labelable.
    assert.deepEqual(client.sent, [], `the dropped row fence paints nothing in a ${names.length}-hearth world`)
    assert.equal(realms(), 4, 'one realms read per read: the fleet, its fence, the inspect, the row')

    client.sent.length = 0
    await poller.tick()
    const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
    const alpha = fleet?.hearths.find((hearth) => hearth.realm === 'alpha')
    assert.deepEqual([alpha?.journal, alpha?.runs[0].seq], ['/hearths/alpha/new.db', 25], 'the next poll reads the new world whole')
  }
})

test('review residual F1-A: a poll whose row fence drops paints no fleet and no run', async () => {
  const runId = 'alpha-run-0000'
  const held = runningOf('alpha', 0, 12)
  const moved = runningOf('alpha', 0, 13)
  const world = (journal) => realmsMap(journal, ['alpha'])
  const page = windowOf([held], null)
  const oldRead = runningRead(12)
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const movedRead = runningRead(13)
  movedRead.summary = { ...movedRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    {
      match: ['system', 'realms'],
      responses: [json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/old.db')), json(world('/hearths/alpha/new.db'))],
    },
    { match: ['runs', `--run=${runId}`], responses: [json(oneRow(moved))] },
    { match: ['runs'], responses: [json(page)] },
    { match: ['runs', 'inspect'], responses: [json(oldRead), json(movedRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  client.sent.length = 0

  // The poll's running run moves, its served row is read, and the map moves
  // under that row: the watcher is painted neither the fleet nor the inspect.
  await poller.tick()
  assert.deepEqual(client.sent, [], 'the dropped row fence paints no fleet and no run')
})

test('review residual F1-B: a journal another realm names after a swap does not fence the old realm’s result', async () => {
  const runId = 'alpha-run-0000'
  const alphaPage = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const betaPage = windowOf([runOf('beta', 0)], null)
  const world = (alpha, beta) => realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? alpha : beta))
  const oldRead = runViewDoc({ seq: 12 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    {
      match: ['system', 'realms'],
      responses: [
        json(world('/hearths/alpha/old.db', '/hearths/beta/forge.db')),
        json(world('/hearths/alpha/old.db', '/hearths/beta/forge.db')),
        json(world('/hearths/alpha/new.db', '/hearths/alpha/old.db')),
      ],
    },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(alphaPage)] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(betaPage)] },
    { match: ['runs', 'inspect'], responses: [json(oldRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: runId } })
  for (let waited = 0; realms() < 3; waited += 10) {
    assert.ok(waited < 10_000, 'the inspect’s map re-read did not finish within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 100))

  // alpha no longer names old.db; beta naming it does not make the read
  // alpha's, so the old realm's snapshot paints nothing.
  assert.deepEqual(client.sent, [], 'a journal another realm names paints nothing for alpha')
  assert.equal(realms(), 3, 'the inspect is fenced by the map read after it')
})

test('review residual M1: a joined hearth publishes nothing when one of its names no longer binds its journal', async () => {
  const runId = 'alpha-run-0000'
  const shared = '/hearths/shared/old.db'
  const page = windowOf([{ ...runOf('alpha', 0), seq: 12 }], null)
  const oldRead = runViewDoc({ seq: 12 })
  oldRead.summary = { ...oldRead.summary, run_id: runId }
  const brokkr = stubBrokkr([
    {
      match: ['system', 'realms'],
      responses: [
        json(realmsDoc(['alpha', 'beta'], () => shared)),
        json(realmsDoc(['alpha', 'beta'], () => shared)),
        json(realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? '/hearths/alpha/new.db' : shared))),
      ],
    },
    { match: ['runs', `--db=${shared}`], responses: [json(page)] },
    { match: ['runs', 'inspect'], responses: [json(oldRead)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha+beta', run: { realm: 'alpha+beta', run_id: runId } })
  for (let waited = 0; realms() < 3; waited += 10) {
    assert.ok(waited < 10_000, 'the joined hearth’s map re-read did not finish within 10s')
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 100))

  // beta still names old.db, but alpha has moved: the label alpha+beta no
  // longer binds that journal, so the snapshot and its run paint nothing.
  assert.deepEqual(client.sent, [], 'a joined hearth with one moved name paints nothing')
  assert.equal(realms(), 3, 'the joined snapshot is fenced by one map read after its reads')
})

test('review residual M2: a poll withholds a fleet its own last map read already contradicts', async () => {
  const heldAlpha = runningOf('alpha', 0, 12)
  const heldBeta = runningOf('beta', 0, 12)
  const movedAlpha = runningOf('alpha', 0, 13)
  const freshAlpha = runningOf('alpha', 0, 25)
  const oldMap = realmsMap('/hearths/alpha/old.db')
  const newMap = realmsMap('/hearths/alpha/new.db')
  const readOf = (run, seq) => {
    const read = runningRead(seq)
    read.summary = { ...read.summary, run_id: run.run_id }
    return read
  }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(oldMap), json(oldMap), json(oldMap), json(oldMap), json(oldMap), json(newMap), json(newMap), json(newMap), json(newMap), json(newMap)] },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(windowOf([heldAlpha], null)), json(windowOf([movedAlpha], null))] },
    { match: ['runs', '--db=/hearths/alpha/new.db'], responses: [json(windowOf([freshAlpha], null))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([heldBeta], null)), json(windowOf([heldBeta], null)), json(windowOf([heldBeta], null))] },
    { match: ['runs', 'inspect'], responses: [json(readOf(heldAlpha, 13)), json(readOf(heldBeta, 12)), json(readOf(freshAlpha, 25)), json(readOf(heldBeta, 12))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  client.sent.length = 0
  const realms = () => brokkr.calls().filter((argv) => commandOf(argv) === 'system realms').length

  // The poll's beta fence resolves the moved map after its alpha fence did
  // not: the old-world fleet it read is no longer labelable and paints nothing.
  await poller.tick()
  assert.deepEqual(client.sent, [], 'the fleet the poll’s last map read contradicts paints nothing')
  assert.equal(realms(), 6, 'one realms read per read: the fleet, its fence, and each running run')

  // The next poll starts from the moved map and reads the new world whole.
  await poller.tick()
  const fleet = client.sent.find((message) => message.type === 'fleet')?.fleet
  const alpha = fleet?.hearths.find((hearth) => hearth.realm === 'alpha')
  const beta = fleet?.hearths.find((hearth) => hearth.realm === 'beta')
  assert.deepEqual([alpha?.journal, alpha?.runs[0].seq], ['/hearths/alpha/new.db', 25], 'the next poll reads the new journal')
  assert.deepEqual([beta?.journal, beta?.runs[0].seq], ['/hearths/beta/forge.db', 12], 'the unchanged hearth is still read')
  assert.equal(realms(), 10, 'the next poll adds one map read per read again')
})

/** The two-hearth map that moves beta to new.db on the `move`th `system realms` read; alpha stays on old.db. */
function movedMap(move) {
  const oldMap = realmsMap('/hearths/alpha/old.db')
  const newMap = realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? '/hearths/alpha/old.db' : '/hearths/beta/new.db'))
  return Array.from({ length: 16 }, (_, index) => json(index + 1 < move ? oldMap : newMap))
}

/** A poller over `rules` with a peer watching `watch`, its host messages recorded. */
function watching(rules, watch, over = {}) {
  const brokkr = stubBrokkr(rules)
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, ...over })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', ...watch })
  return { brokkr, poller, client }
}

/** Wait until `done`, then let any last paint land. */
async function until(done, what) {
  for (let waited = 0; !done(); waited += 10) {
    assert.ok(waited < 10_000, `${what} did not settle within 10s`)
    await new Promise((wake) => setTimeout(wake, 10))
  }
  await new Promise((wake) => setTimeout(wake, 100))
}

/** The calls of one verb the stub Brokkr answered. */
const callsOf = (brokkr, verb) => brokkr.calls().filter((argv) => commandOf(argv) === verb).length

/** The moved-map world's rules: alpha and beta pages, and the inspect answers. */
function movedRules({ move, alpha, beta, inspect = [] }) {
  return [
    { match: ['system', 'realms'], responses: movedMap(move) },
    { match: ['runs', '--db=/hearths/alpha/old.db'], responses: alpha.map(json) },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: beta.map(json) },
    ...(inspect.length === 0 ? [] : [{ match: ['runs', 'inspect'], responses: inspect.map(json) }]),
  ]
}

test('review 907p6 R-1(a): a snapshot withholds a fleet its own last map read contradicts', async () => {
  const heldAlpha = runningOf('alpha', 0, 12)
  const heldBeta = runningOf('beta', 0, 25)
  const inspect = runningRead(12)
  inspect.summary = { ...inspect.summary, run_id: heldAlpha.run_id }
  const { brokkr, client } = watching(
    movedRules({ move: 3, alpha: [windowOf([heldAlpha], null)], beta: [windowOf([heldBeta], null)], inspect: [inspect] }),
    { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: heldAlpha.run_id } },
  )
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the snapshot’s map reads')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'the fleet, its fence and the inspect read one map each')
  assert.deepEqual(client.sent, [], 'a fleet beta left behind paints nothing')
})

test('review 907p6 R-1(b): Show more withholds a fleet whose other hearth moved', async () => {
  const cursor = 'needs-you:1:alpha-run-0000'
  const { brokkr, client } = watching(
    movedRules({
      move: 3,
      alpha: [windowOf([runOf('alpha', 0)], cursor), windowOf([runOf('alpha', 1)], null)],
      beta: [windowOf([runOf('beta', 0)], null)],
    }),
    { view: 'realm', realm: 'alpha', run: null },
  )
  await until(() => client.sent.length > 0, 'the snapshot')
  client.sent.length = 0
  client.receive({ type: 'more', realm: 'alpha' })
  await until(() => callsOf(brokkr, 'system realms') >= 3 && brokkr.calls().some((argv) => argv.some((word) => word.startsWith('--after='))), 'the Show more page')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'the snapshot and the page each read the map once more')
  assert.deepEqual(client.sent, [], 'the paged fleet beta left behind paints nothing')
})

test('review 907p6 R-2: a withheld snapshot leaves its client owed the fleet the next poll sends', async () => {
  const heldAlpha = { ...runOf('alpha', 0), seq: 12 }
  const heldBeta = { ...runOf('beta', 0), seq: 25 }
  const map = realmsMap('/hearths/alpha/forge.db')
  const inspect = runViewDoc({ seq: 12 })
  inspect.summary = { ...inspect.summary, run_id: heldAlpha.run_id }
  const { brokkr, poller, client } = watching(
    [
      { match: ['system', 'realms'], responses: [json(map), json(map), { stderr: 'transient realms read failure', code: 1 }, json(map), json(map), json(map)] },
      { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([heldAlpha], null))] },
      { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([heldBeta], null))] },
      { match: ['runs', 'inspect'], responses: [json(inspect)] },
    ],
    { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: heldAlpha.run_id } },
  )
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the withheld snapshot')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'the snapshot reads the map twice and the inspect fence once')
  assert.deepEqual(client.sent, [], 'the failed fence paints no snapshot')
  client.sent.length = 0
  await poller.tick()
  assert.equal(callsOf(brokkr, 'system realms'), 6, 'the poll reads the map for the fleet, its fence and the inspect fence')
  const fleet = client.sent.find((message) => message.type === 'fleet')
  assert.ok(fleet, 'the next successful poll sends the withheld fleet')
  assert.deepEqual(
    fleet.fleet.hearths.map((hearth) => [hearth.realm, hearth.journal]),
    [['alpha', '/hearths/alpha/forge.db'], ['beta', '/hearths/beta/forge.db']],
    'the client is owed the fleet installed while its snapshot was withheld',
  )
})

/**
 * The world where a second client's snapshot installs a newer fleet while the
 * first client's poll holds an inspect, then beta moves to a new journal: the
 * poll's own last map contradicts the newer fleet. Returns the first client
 * with its snapshot cleared, the second, and the stub.
 */
async function overlappingPoll() {
  const held = { ...runOf('alpha', 0), seq: 12 }
  const beta = { ...runOf('beta', 0), seq: 25 }
  const oldMap = realmsMap('/hearths/alpha/forge.db')
  const newMap = realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? '/hearths/alpha/forge.db' : '/hearths/beta/new.db'))
  const read = runViewDoc({ seq: 12 })
  read.summary = { ...read.summary, run_id: held.run_id }
  const brokkr = stubBrokkr([
    // Seven reads resolve the old map: the first snapshot, the poll's fleet and
    // its fence, the second snapshot's fleet and fence. The eighth is the
    // held inspect's fence, after beta moved.
    { match: ['system', 'realms'], responses: [...Array.from({ length: 7 }, () => json(oldMap)), json(newMap)] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([held], null))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([beta], null))] },
    { match: ['runs', '--db=/hearths/beta/new.db'], responses: [json(windowOf([beta], null))] },
    { match: ['runs', 'inspect'], responses: [json(read), { ...json(read), sleep_ms: 700 }] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: held.run_id } })
  await until(() => client.sent.length > 0, 'the first client’s snapshot')
  client.sent.length = 0
  const ticking = poller.tick()
  await until(() => callsOf(brokkr, 'runs inspect') >= 2, 'the poll’s held inspect')
  // The second snapshot installs its fleet and paints itself while the first
  // poll still waits; the held inspect's fence then resolves the moved map.
  const second = await attached(poller, { view: 'realm', realm: 'beta', run: null })
  await ticking
  return { brokkr, client, second }
}

test('review 907p6 finding 1: a poll withholds a newer installed fleet its own last map contradicts', async () => {
  const { brokkr, client, second } = await overlappingPoll()
  const painted = second.sent.find((message) => message.type === 'snapshot')
  assert.equal(painted?.fleet.hearths.find((hearth) => hearth.realm === 'beta').journal, '/hearths/beta/forge.db', 'the second client painted the old world before the move')
  assert.equal(callsOf(brokkr, 'system realms'), 8, 'the poll’s held inspect is fenced by the moved map')
  assert.deepEqual(client.sent, [], 'the poll paints nothing from the newer fleet the moved map contradicts')
})

test('review 907p6 finding 2: a fleet installed while one snapshot is withheld is owed to every client', async () => {
  const alpha12 = { ...runOf('alpha', 0), seq: 12 }
  const alpha13 = { ...alpha12, seq: 13 }
  const beta = { ...runOf('beta', 0), seq: 25 }
  const map = realmsMap('/hearths/alpha/forge.db')
  const read = runViewDoc({ seq: 13 })
  read.summary = { ...read.summary, run_id: alpha13.run_id }
  const brokkr = stubBrokkr([
    // The second snapshot's inspect fence is refused once; every later read
    // resolves the same map.
    { match: ['system', 'realms'], responses: [json(map), json(map), json(map), json(map), { stderr: 'transient realms read failure', code: 1 }, json(map)] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([alpha12], null)), json(windowOf([alpha13], null))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([beta], null))] },
    { match: ['runs', 'inspect'], responses: [json(read)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const first = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  assert.equal(first.sent[0].fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs[0].seq, 12, 'the first client painted the fleet before alpha advanced')
  first.sent.length = 0
  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: alpha13.run_id } })
  await until(() => callsOf(brokkr, 'system realms') >= 5, 'the withheld second snapshot')
  assert.deepEqual(second.sent, [], 'the withheld snapshot paints nothing')
  assert.deepEqual(first.sent, [], 'the second client’s install paints the first client nothing')
  await poller.tick()
  const fleet = first.sent.find((message) => message.type === 'fleet')
  assert.ok(fleet, 'the next successful poll sends the first client the fleet the install superseded')
  assert.equal(fleet.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs[0].seq, 13, 'the first client is owed the installed fleet')
})

test('review 907p6 finding 2b: a withheld snapshot of an unchanged fleet still owes its client that fleet', async () => {
  const held = { ...runOf('alpha', 0), seq: 12 }
  const beta = { ...runOf('beta', 0), seq: 25 }
  const map = realmsMap('/hearths/alpha/forge.db')
  const read = runViewDoc({ seq: 12 })
  read.summary = { ...read.summary, run_id: held.run_id }
  const brokkr = stubBrokkr([
    // The second client's snapshot reads the fleet the first already
    // installed, so nothing changes; its inspect fence is refused once.
    { match: ['system', 'realms'], responses: [json(map), json(map), json(map), json(map), { stderr: 'transient realms read failure', code: 1 }, json(map)] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([held], null))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([beta], null))] },
    { match: ['runs', 'inspect'], responses: [json(read)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const first = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  assert.equal(first.sent[0].fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs[0].seq, 12, 'the first client installed the fleet')
  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: held.run_id } })
  await until(() => callsOf(brokkr, 'system realms') >= 5, 'the withheld unchanged snapshot')
  assert.deepEqual(second.sent, [], 'the withheld snapshot paints nothing')
  await poller.tick()
  const fleet = second.sent.find((message) => message.type === 'fleet')
  assert.ok(fleet, 'the next successful poll sends the fleet the unchanged snapshot withheld')
  assert.equal(fleet.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs[0].seq, 12, 'the client is owed the fleet already installed')
})

test('review 907p6 reforge: a snapshot’s retained-page row patch is owed to every other client', async () => {
  const cursor = 'needs-you:1:alpha-run-0000'
  const held = runOf('alpha', 0)
  const paged = { ...runOf('alpha', 1), seq: 12 }
  const advanced = { ...paged, seq: 13 }
  const beta = runOf('beta', 0)
  const map = realmsMap('/hearths/alpha/forge.db')
  const read = runViewDoc({ seq: 13 })
  read.summary = { ...read.summary, run_id: paged.run_id }
  const brokkr = stubBrokkr([
    { match: ['system', 'realms'], responses: [json(map)] },
    { match: ['runs', `--after=${cursor}`], responses: [json(windowOf([paged], null))] },
    { match: ['runs', `--run=${paged.run_id}`], responses: [json(oneRow(advanced))] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([held], cursor))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([beta], null))] },
    { match: ['runs', 'inspect'], responses: [json(read)] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const first = await attached(poller, { view: 'realm', realm: 'alpha', run: null })
  first.sent.length = 0
  first.receive({ type: 'more', realm: 'alpha' })
  const pagedFleet = await heard(first)
  assert.equal(pagedFleet.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs.at(-1).seq, 12, 'the first client paged alpha-run-0001 at its old head')

  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: paged.run_id } })
  await until(() => second.sent.some((message) => message.type === 'snapshot'), 'the second client’s snapshot')
  const painted = second.sent.find((message) => message.type === 'snapshot')
  assert.equal(painted.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs.at(-1).seq, 13, 'the snapshot paints the moved row')
  assert.deepEqual(first.sent, [], 'the snapshot paints the first client nothing')

  const before = callsOf(brokkr, 'system realms')
  first.sent.length = 0
  await poller.tick()
  assert.equal(callsOf(brokkr, 'system realms') - before, 3, 'the poll reads the map for the fleet, its fence and the watched run’s fence')
  const fleet = first.sent.find((message) => message.type === 'fleet')
  assert.ok(fleet, 'the next poll sends the first client the fleet the snapshot patched')
  assert.equal(fleet.fleet.hearths.find((hearth) => hearth.realm === 'alpha').runs.at(-1).seq, 13, 'the first client is owed the patched fleet')
})

/** Every path that publishes a fleet, each behind a moved map. */
function publishingPaths() {
  const heldAlpha = runningOf('alpha', 0, 12)
  const heldBeta = runningOf('beta', 0, 12)
  const parkedBeta = { ...runOf('beta', 0), seq: 12 }
  const readOf = (run, seq) => {
    const read = runningRead(seq)
    read.summary = { ...read.summary, run_id: run.run_id }
    return read
  }
  return [
    {
      name: 'snapshot',
      async run() {
        const { brokkr, client } = watching(
          movedRules({ move: 3, alpha: [windowOf([heldAlpha], null)], beta: [windowOf([heldBeta], null)], inspect: [readOf(heldAlpha, 12)] }),
          { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: heldAlpha.run_id } },
        )
        await until(() => callsOf(brokkr, 'system realms') >= 3, 'the snapshot')
        return client
      },
    },
    {
      name: 'Show more',
      async run() {
        const cursor = 'needs-you:1:alpha-run-0000'
        const { brokkr, client } = watching(
          movedRules({
            move: 3,
            alpha: [windowOf([runOf('alpha', 0)], cursor), windowOf([runOf('alpha', 1)], null)],
            beta: [windowOf([runOf('beta', 0)], null)],
          }),
          { view: 'realm', realm: 'alpha', run: null },
        )
        await until(() => client.sent.length > 0, 'the snapshot')
        client.sent.length = 0
        client.receive({ type: 'more', realm: 'alpha' })
        await until(() => callsOf(brokkr, 'system realms') >= 3, 'the Show more page')
        return client
      },
    },
    {
      name: 'poll',
      async run() {
        const { brokkr, poller, client } = watching(
          [
            { match: ['runs', `--run=${heldAlpha.run_id}`], responses: [json(oneRow({ ...heldAlpha, seq: 13 }))] },
            ...movedRules({ move: 6, alpha: [windowOf([heldAlpha], null)], beta: [windowOf([parkedBeta], null)], inspect: [readOf(heldAlpha, 13)] }),
          ],
          { view: 'realm', realm: 'alpha', run: null },
        )
        await until(() => client.sent.length > 0, 'the snapshot')
        client.sent.length = 0
        await poller.tick()
        assert.equal(callsOf(brokkr, 'system realms'), 6, 'the poll’s step fences read the moved map')
        return client
      },
    },
    {
      name: 'poll over a newer install',
      async run() {
        const { brokkr, client } = await overlappingPoll()
        assert.equal(callsOf(brokkr, 'system realms'), 8, 'the poll’s held inspect is fenced by the moved map')
        return client
      },
    },
    {
      name: 'open run’s row',
      async run() {
        const { brokkr, poller, client } = watching(
          [
            { match: ['runs', `--run=${heldAlpha.run_id}`], responses: [json(oneRow({ ...heldAlpha, seq: 13 }))] },
            ...movedRules({ move: 7, alpha: [windowOf([heldAlpha], null)], beta: [windowOf([parkedBeta], null)], inspect: [readOf(heldAlpha, 12), readOf(heldAlpha, 13)] }),
          ],
          { view: 'realm', realm: 'alpha', run: { realm: 'alpha', run_id: heldAlpha.run_id } },
        )
        await until(() => client.sent.length > 0, 'the snapshot')
        client.sent.length = 0
        await poller.tick()
        assert.equal(callsOf(brokkr, 'system realms'), 7, 'the poll’s row fence reads the moved map')
        return client
      },
    },
  ]
}

/**
 * A realms-view payload carries the overview and the snapshot's workspace and
 * ask beside the fleet: the no-map (unresolved) and mapped (moved) worlds.
 */
function realmsWorlds() {
  return [
    {
      name: 'no-map world',
      over: { workspace: noMapFolder(), ask: true },
      rules: () => [
        { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NOT_A_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP] },
        { match: ['runs'], responses: [json(noMapPage(12))] },
        { match: ['queue', 'list'], responses: [json([])] },
        { match: ['runs', 'muninn', 'list'], responses: [json([])] },
        { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
      ],
      watch: { view: 'realms', realm: ONE_HEARTH, run: null },
      journals: [[ONE_HEARTH, null]],
    },
    {
      name: 'mapped world',
      over: { workspace: '/workspace', ask: true },
      rules: () => {
        const oldMap = json(realmsMap('/hearths/alpha/old.db'))
        const newMap = json(realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? '/hearths/alpha/old.db' : '/hearths/beta/new.db')))
        return [
          { match: ['runs', '--db=/hearths/alpha/old.db'], responses: [json(windowOf([{ ...runOf('alpha', 0), seq: 12 }], null))] },
          { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([runOf('beta', 0)], null))] },
          { match: ['runs', '--db=/hearths/beta/new.db'], responses: [json(windowOf([runOf('beta', 0)], null))] },
          { match: ['system', 'realms'], responses: [oldMap, oldMap, oldMap, oldMap, oldMap, newMap, newMap, newMap, newMap, newMap] },
          { match: ['queue', 'list'], responses: [json([])] },
          { match: ['runs', 'muninn', 'list'], responses: [json([])] },
          { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
        ]
      },
      watch: { view: 'realms', realm: 'alpha', run: null },
      journals: [['alpha', '/hearths/alpha/old.db'], ['beta', '/hearths/beta/new.db']],
    },
  ]
}

/** A withheld realms payload is repaid whole: fleet, workspace and ask, then overview. */
async function assertRealmsRepaid(world) {
  const { brokkr, poller, client } = watching(world.rules(), world.watch, world.over)
  await until(() => client.sent.some((message) => message.type === 'snapshot'), `${world.name}’s priming snapshot`)
  client.sent.length = 0
  await poller.tick()
  assert.deepEqual(client.sent.map((message) => message.type), ['overview'], `${world.name} primes the shared overview`)
  const primed = client.sent[0].overview
  client.sent.length = 0
  client.receive({ type: 'watch', ...world.watch })
  await until(() => callsOf(brokkr, 'system realms') >= 6, `${world.name}’s withheld realms snapshot`)
  assert.deepEqual(client.sent, [], `${world.name}’s realms snapshot behind a moved or unresolved map paints nothing`)
  await poller.tick()
  assert.deepEqual(client.sent.map((message) => message.type), ['fleet', 'overview'], `${world.name}’s withheld realms payload is repaid whole`)
  const [fleet, overview] = client.sent
  assert.deepEqual(fleet.fleet.hearths.map((hearth) => [hearth.realm, hearth.journal]), world.journals, `${world.name}’s fleet is the world the next poll read`)
  assert.deepEqual([fleet.workspace, fleet.ask], [world.over.workspace, true], `${world.name}’s fleet carries the withheld snapshot’s workspace and ask`)
  assert.deepEqual(overview.overview, primed, `${world.name}’s unchanged overview is repaid, not the fleet alone`)
  // The paid overview is cleared once repaid: the next unchanged poll must not
  // send it a second time (R-2).
  client.sent.length = 0
  await poller.tick()
  assert.deepEqual(client.sent, [], `${world.name}’s repaid overview is not sent again unchanged`)
}

test('review 907p6: every publishing path withholds a fleet one moved map contradicts', async () => {
  for (const path of publishingPaths()) {
    const client = await path.run()
    assert.deepEqual(client.sent, [], `${path.name} paints nothing from the moved map`)
  }
  // The failed paths above paint nothing; the next successful gate repays the
  // whole withheld payload, overview included, even when its words did not
  // move (R-2, ruling 5).
  for (const world of realmsWorlds()) await assertRealmsRepaid(world)
})

// The no-map world is a confirmed absence only when the map read failed and
// no `realms.json` is on disk (here.js's one rule); any other refusal at a
// fence withholds the publication and leaves the client owed.

/** A `brokkr system realms` refusal that says the workspace names no map. */
const NO_MAP = { stderr: 'brokkr system realms was refused: this workspace names no realms map', code: 1 }

/** A map read that did not resolve: a successful process whose output is not the readout. */
const NOT_A_MAP = { stdout: 'this is not a realms document' }

/** A no-map world's default-journal page holding the parked run at `seq`. */
const noMapPage = (seq = 12) => windowOf([{ ...runOf('alpha', 0), seq }], null)

/** A fresh workspace whose map is absent until a test writes one. */
const noMapFolder = () => mkdtempSync(join(tmpdir(), 'brokkr-console-907p7-'))

/** The run view of `runId` at `seq`, as the no-map world's inspect serves it. */
function noMapView(runId, seq) {
  const view = runViewDoc({ seq })
  view.summary = { ...view.summary, run_id: runId }
  return view
}

test('chief confirms adversarial H1-A: unresolved final fence after concurrent install paints nothing', async () => {
  const runId = runOf('alpha', 0).run_id
  const workspace = noMapFolder()
  const brokkr = stubBrokkr([
    // A's snapshot resolves the absent map three times; the poll's fleet and
    // fence resolve it twice more; B's snapshot, with no open run, twice more;
    // the poll's held inspect is then fenced by a read that is not a map.
    { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NOT_A_MAP] },
    { match: ['runs'], responses: [json(noMapPage(12))] },
    { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 12)), { ...json(noMapView(runId, 12)), sleep_ms: 700 }] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, workspace })
  const first = peer()
  first.receive = poller.attach(first)
  first.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } })
  await until(() => first.sent.some((message) => message.type === 'snapshot'), 'A’s snapshot')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'A’s snapshot resolves the map for its fleet, its fence and its inspect')
  first.sent.length = 0

  const ticking = poller.tick()
  await until(() => callsOf(brokkr, 'runs inspect') >= 2, 'the poll’s held inspect')

  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: null })
  await until(() => second.sent.some((message) => message.type === 'snapshot'), 'B’s snapshot')
  assert.equal(callsOf(brokkr, 'system realms'), 7, 'B’s snapshot installs a newer, unchanged fleet while the poll holds its inspect')

  await ticking
  assert.equal(callsOf(brokkr, 'system realms'), 8, 'the poll’s final fence is the read that did not resolve')
  assert.deepEqual(first.sent, [], 'an unresolved final fence withholds even on the superseded path')
})

test('chief H1-A Realms view: unresolved final fence after concurrent install paints nothing', async () => {
  const runId = runOf('alpha', 0).run_id
  const workspace = noMapFolder()
  const brokkr = stubBrokkr([
    // A's snapshot resolves the absent map three times; the poll's fleet and
    // fence resolve it twice more; B's runless snapshot, twice more; the
    // poll's held inspect is then fenced by a read that is not a map. The
    // last three answer the next poll's fleet, its fence and the run's fence.
    { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NOT_A_MAP, NO_MAP, NO_MAP, NO_MAP] },
    { match: ['runs'], responses: [json(noMapPage(12))] },
    { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 12)), { ...json(noMapView(runId, 12)), sleep_ms: 700 }] },
    { match: ['queue', 'list'], responses: [json([])] },
    { match: ['runs', 'muninn', 'list'], responses: [json([])] },
    { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, workspace })
  const first = peer()
  first.receive = poller.attach(first)
  first.receive({ type: 'watch', view: 'realms', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } })
  await until(() => first.sent.some((message) => message.type === 'snapshot'), 'A’s snapshot')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'A’s snapshot resolves the map for its fleet, its fence and its inspect')
  assert.deepEqual([first.sent[0].type, first.sent[0].overview.queue.value], ['snapshot', []], 'A’s snapshot carries an overview')
  first.sent.length = 0

  const ticking = poller.tick()
  await until(() => callsOf(brokkr, 'runs inspect') >= 2, 'the poll’s held inspect')

  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: null })
  await until(() => second.sent.some((message) => message.type === 'snapshot'), 'B’s snapshot')
  assert.equal(callsOf(brokkr, 'system realms'), 7, 'B’s snapshot installs a newer, unchanged fleet while the poll holds its inspect')

  await ticking
  assert.equal(callsOf(brokkr, 'system realms'), 8, 'the poll’s final fence is the read that did not resolve')
  assert.deepEqual(first.sent, [], 'an unresolved final fence withholds the overview too, on the superseded path')

  // A already holds the fleet its snapshot painted; the next successful gate
  // repays the overview the withheld tick never sent, and nothing else.
  await poller.tick()
  assert.deepEqual(first.sent.map((message) => message.type), ['overview'], 'the next successful gate repays the withheld overview')
})

test('chief L1: a withheld overview is repaid after a concurrent install even though its words did not move', async () => {
  const oldMap = json(realmsMap('/hearths/alpha/forge.db'))
  const newMap = json(realmsDoc(['alpha', 'beta'], (name) => (name === 'alpha' ? '/hearths/alpha/forge.db' : '/hearths/beta/new.db')))
  const queued = [{ entry: 1, state: 'admitted', added_at: '2026-10-13T08:30:00Z', launch: { feature: 'queued feature', bundle: { dir: 'self' } }, admission: { standing: 'admissible', reasons: [] } }]
  const brokkr = stubBrokkr([
    // Six reads resolve the old map: A's snapshot and the first poll twice
    // each, the withheld poll's fleet and its fence. B's snapshot then reads
    // the new map twice and installs it while the withheld poll holds its
    // queue read; the next poll reads the new map twice more.
    { match: ['system', 'realms'], responses: [...Array.from({ length: 6 }, () => oldMap), newMap, newMap, newMap, newMap] },
    { match: ['runs', '--db=/hearths/alpha/forge.db'], responses: [json(windowOf([runOf('alpha', 0)], null))] },
    { match: ['runs', '--db=/hearths/beta/forge.db'], responses: [json(windowOf([runOf('beta', 0)], null))] },
    { match: ['runs', '--db=/hearths/beta/new.db'], responses: [json(windowOf([runOf('beta', 0)], null))] },
    { match: ['queue', 'list'], responses: [json([]), json([]), { ...json(queued), sleep_ms: 800 }, json(queued)] },
    { match: ['runs', 'muninn', 'list'], responses: [json([])] },
    { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000 })
  const first = await attached(poller, { view: 'realms', run: null })
  assert.deepEqual(first.sent[0].overview.queue.value, [], 'A’s snapshot primes an empty queue')
  first.sent.length = 0
  await poller.tick()
  assert.deepEqual(first.sent.map((message) => message.type), ['overview'], 'the first poll primes the shared overview')
  first.sent.length = 0

  const ticking = poller.tick()
  await until(() => callsOf(brokkr, 'queue list') >= 3, 'the withheld poll’s queue read')
  const second = await attached(poller, { view: 'realm', run: null })
  assert.equal(second.sent[0].fleet.hearths.find((hearth) => hearth.realm === 'beta').journal, '/hearths/beta/new.db', 'B installs the new map’s fleet')
  await ticking
  assert.deepEqual(first.sent, [], 'the overview the old map contradicts is withheld')

  await poller.tick()
  assert.deepEqual(first.sent.map((message) => message.type), ['fleet', 'overview'], 'the next gate repays the overview even though its words did not move')
  assert.deepEqual(first.sent[1].overview.queue.value.map((entry) => entry.feature), ['queued feature'], 'the repaid overview carries the queue entry that was withheld')
})

test('chief confirms adversarial H1-B: ELOOP is not confirmed absence', async () => {
  const runId = runOf('alpha', 0).run_id
  const workspace = noMapFolder()
  const brokkr = stubBrokkr([
    // The snapshot's fleet read and its fence confirm the no-map world; the
    // inspect's fence, after the map becomes a symlink loop, is a failed read.
    { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, { stderr: 'realms map read failed: too many levels of symbolic links', code: 1 }] },
    { match: ['runs'], responses: [json(noMapPage(12))] },
    { match: ['runs', 'inspect'], responses: [{ ...json(noMapView(runId, 12)), sleep_ms: 400 }] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, workspace })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } })
  await until(() => callsOf(brokkr, 'system realms') >= 2, 'the snapshot’s no-map fleet fence')
  symlinkSync('realms.json', join(workspace, 'realms.json'))
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the inspect’s failed fence')
  assert.deepEqual(client.sent, [], 'a symlink loop is not a confirmed absence')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'the inspect fence is the read that failed')
})

test('review 907L H1: a failed map read is not a no-map world', async () => {
  const workspace = noMapFolder()
  const runId = runOf('alpha', 0).run_id
  const brokkr = stubBrokkr([
    // The first two reads confirm the no-map world; the inspect's fence is a
    // failed read while a map is on disk, which the console must report.
    { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, { stderr: 'realms map read failed: permission denied', code: 1, sleep_ms: 300 }] },
    { match: ['runs'], responses: [json(noMapPage())] },
    { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 12))] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, workspace })
  const client = peer()
  client.receive = poller.attach(client)
  client.receive({ type: 'watch', view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } })
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the refused inspect fence')
  writeFileSync(join(workspace, 'realms.json'), '{"schema": "forge.realms/v3", "realms": []}')
  await new Promise((wake) => setTimeout(wake, 500))
  assert.deepEqual(client.sent, [], 'a failed map read is not a confirmed no-map world')
  assert.equal(callsOf(brokkr, 'system realms'), 3, 'the inspect fence is the read that failed')
})

test('review 907p7 H1: a snapshot paints nothing when its open run’s fence is not a map', async () => {
  const runId = runOf('alpha', 0).run_id
  const { brokkr, client } = watching(
    [
      { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NOT_A_MAP] },
      { match: ['runs'], responses: [json(noMapPage())] },
      { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 12))] },
    ],
    { view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } },
    { workspace: noMapFolder() },
  )
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the snapshot’s refused fence')
  assert.deepEqual(client.sent, [], 'a snapshot paints nothing behind a fence that did not resolve')
})

test('review 907p7 H1: a poll withholds a no-map fleet whose run fence is not a map', async () => {
  const runId = runOf('alpha', 0).run_id
  const { brokkr, poller, client } = watching(
    [
      // The snapshot resolves the no-map world three times; the poll’s fleet
      // and its run fence follow, and the run fence is the read that fails.
      { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NO_MAP, NO_MAP, NO_MAP, NOT_A_MAP] },
      { match: ['runs'], responses: [json(noMapPage(12)), json(noMapPage(13))] },
      { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 12)), json(noMapView(runId, 13))] },
    ],
    { view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } },
    { workspace: noMapFolder() },
  )
  await until(() => client.sent.length > 0, 'the snapshot')
  assert.deepEqual(client.sent.map((message) => message.type), ['snapshot'])
  client.sent.length = 0
  await poller.tick()
  assert.deepEqual(client.sent, [], 'a poll paints nothing behind a fence that did not resolve')
  assert.equal(callsOf(brokkr, 'system realms'), 6, 'the poll’s run fence is the read that failed')
})

test('review 907p7 H1: Show more withholds a no-map page whose fence is not a map', async () => {
  const cursor = 'needs-you:1:alpha-run-0000'
  const { brokkr, client } = watching(
    [
      { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NOT_A_MAP] },
      { match: ['runs', `--after=${cursor}`], responses: [json(windowOf([{ ...runOf('alpha', 1), seq: 13 }], null))] },
      { match: ['runs'], responses: [json(windowOf([{ ...runOf('alpha', 0), seq: 12 }], cursor))] },
    ],
    { view: 'realm', realm: ONE_HEARTH, run: null },
    { workspace: noMapFolder() },
  )
  await until(() => client.sent.length > 0, 'the snapshot')
  client.sent.length = 0
  client.receive({ type: 'more', realm: ONE_HEARTH })
  await until(() => callsOf(brokkr, 'system realms') >= 3, 'the page’s refused fence')
  assert.deepEqual(client.sent, [], 'Show more paints nothing behind a fence that did not resolve')
})

test('review 907p7 H1: the open run’s row withholds a no-map snapshot whose row fence is not a map', async () => {
  const runId = runOf('alpha', 0).run_id
  const held = { ...runOf('alpha', 0), seq: 12 }
  const { brokkr, client } = watching(
    [
      // The snapshot resolves the no-map world for the fleet, its fence and
      // the inspect; the row read after the moved inspect is the failed fence.
      { match: ['system', 'realms'], responses: [NO_MAP, NO_MAP, NO_MAP, NOT_A_MAP] },
      { match: ['runs', `--run=${runId}`], responses: [json(oneRow({ ...held, seq: 13 }))] },
      { match: ['runs'], responses: [json(windowOf([held], null))] },
      { match: ['runs', 'inspect'], responses: [json(noMapView(runId, 13))] },
    ],
    { view: 'realm', realm: ONE_HEARTH, run: { realm: ONE_HEARTH, run_id: runId } },
    { workspace: noMapFolder() },
  )
  await until(() => callsOf(brokkr, 'system realms') >= 4, 'the row’s refused fence')
  assert.deepEqual(client.sent, [], 'the open run’s row paints nothing behind a fence that did not resolve')
})

test('review 907p7 low 1: a withheld snapshot owes the overview, workspace and ask, not the fleet alone', async () => {
  const held = { ...runOf('alpha', 0), seq: 12 }
  const map = realmsDoc(['alpha'], () => '/hearths/alpha/forge.db')
  const brokkr = stubBrokkr([
    // A's snapshot and its priming poll resolve the map four times; B's
    // snapshot reads it twice more and its fleet fence is refused once.
    { match: ['system', 'realms'], responses: [json(map), json(map), json(map), json(map), json(map), { stdout: 'not JSON' }, json(map), json(map)] },
    { match: ['runs'], responses: [json(windowOf([held], null))] },
    { match: ['queue', 'list'], responses: [json([])] },
    { match: ['runs', 'muninn', 'list'], responses: [json([])] },
    { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
  ])
  const poller = pollerOf({ brokkr: brokkrOf(brokkr.config), pollMs: 60_000, workspace: '/workspace', ask: true })
  const first = await attached(poller, { view: 'realms', run: null })
  const primed = first.sent[0].overview
  first.sent.length = 0
  await poller.tick()
  assert.deepEqual(first.sent.map((message) => message.type), ['overview'], 'the first realms client primes the shared overview')

  const second = peer()
  second.receive = poller.attach(second)
  second.receive({ type: 'watch', view: 'realms', run: null })
  await until(() => callsOf(brokkr, 'system realms') >= 6, 'the withheld second snapshot')
  assert.deepEqual(second.sent, [], 'the withheld snapshot paints nothing')
  await poller.tick()
  assert.deepEqual(second.sent.map((message) => message.type), ['fleet', 'overview'], 'the whole withheld snapshot is repaid, not the fleet alone')
  const [fleet, overview] = second.sent
  assert.deepEqual([fleet.workspace, fleet.ask], ['/workspace', true], 'the fleet carries the snapshot’s workspace and ask')
  assert.deepEqual(overview.overview, primed, 'the unchanged overview is repaid to the client that never saw it')
})
