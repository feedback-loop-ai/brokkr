// The readouts and verbs the console uses, each one argv built in one place
// (decision 0071 ruling 10) and each readout parsed by `readouts.js`. A run is
// addressed by its id and, in a world of several hearths, the journal its
// realm's listing names (`--db`), never by a path the browser sent. Every
// value is passed as `--flag=value`, so a value that opens with `-` (a reason
// can) is never read as a flag.
import { FLEET_WINDOW } from './config.js'
import { launch, run } from './runner.js'
import { analyticsOf, fleetOf, graphOf, jsonOf, muninnOf, oneRunOf, pageOf, queueOf, realmsOf, runViewOf, transcriptReadOf } from './readouts.js'

/** The two `brokkr runs operator` commands the console presses. */
const OPERATOR = ['retry', 'stop']

const flag = (name, value) => `--${name}=${value}`

/** `--realm=<name>`, or nothing when the readout is asked over every realm (or a one-hearth world). */
const realmOf = (realm) => (realm === null ? [] : [flag('realm', realm)])

/**
 * The bundle a run is resumed under: the operator's override when one is
 * set, else the recipe its start recorded, else `null` and nothing is sent.
 */
export function resumeSource(override, recipe) {
  if (override.kind === 'bundle') return flag('bundle', override.path)
  if (override.kind === 'recipe') return flag('recipe', override.name)
  return recipe === null || recipe === undefined ? null : flag('recipe', recipe)
}

/**
 * `--run=<id>`, and `--db=<journal>` for a run in a many-hearth world. A
 * target that names `db` keeps its cache journal and its argv apart, so a
 * one-hearth map can own its retained pages without gaining a `--db`.
 */
function runOf(target) {
  const journal = target.db === undefined ? target.journal : target.db
  const db = journal === null ? [] : [flag('db', journal)]
  return [flag('run', target.run_id), ...db]
}

/** The flag each field of a stop's or a close's ending is typed as (decision 0064 ruling 4). */
const ENDING_FLAGS = [['cause', 'cause'], ['by_run', 'by-run'], ['by_ref', 'by-ref']]

/** `--cause=<cause>`, and the citations it carries, for an `ending`; nothing for `null`. */
function endingArgv(ending) {
  if (ending === null) return []
  return ENDING_FLAGS.filter(([field]) => ending[field] !== undefined).map(([field, name]) => flag(name, ending[field]))
}

/** One argv word as a POSIX shell reads it: bare when it can be, else single-quoted. */
function shellQuote(word) {
  return /^[\w@%+=:,./-]+$/.test(word) ? word : `'${word.replaceAll("'", "'\\''")}'`
}

/** `runs inspect`'s own argv, without `--json`: the read, the assistant tool and the pasted command share it. */
export function inspectArgv(target) {
  return ['runs', 'inspect', ...runOf(target)]
}

/** `runs transcript`'s own argv, without `--json`: the readout and the assistant tool share it. */
export function transcriptArgv(target, seat) {
  return ['runs', 'transcript', ...runOf(target), flag('seat', seat)]
}

/** The command that reads `target` as the console does, as words the operator can paste. */
function inspectHint(target) {
  return ['brokkr', ...inspectArgv(target)].map(shellQuote).join(' ')
}

/**
 * One hearth's fleet argv, without `--db` in a one-hearth world (part 1's
 * hint rule): a window of rows and, when asked, the page after `after`.
 */
function fleetArgv(journal, after) {
  const db = journal === null ? [] : [flag('db', journal)]
  const page = after === null ? [] : [flag('after', after)]
  return ['runs', '--json', ...db, flag('limit', FLEET_WINDOW), ...page]
}

/**
 * The console's view of the `brokkr` binary.
 * @param {object} config the runner's configuration, with `resume` (see config.js)
 */
export function brokkrOf(config) {
  const read = async (argv, what, parse) => parse(jsonOf(await run(config, argv), what))
  return {
    fleet: () => read(['runs', '--json'], 'brokkr runs', fleetOf),
    /** One hearth's first page, or the page after `after`, with its `next` and `behind` kept (the fleet read). */
    fleetPage: (journal = null, after = null) => read(fleetArgv(journal, after), 'brokkr runs', pageOf),
    /** One run's row, the same page wire the paged read gives, holding that run's `RunRow` whole. */
    runRow: (target) => read(['runs', '--json', ...runOf(target)], 'brokkr runs', oneRunOf),
    inspect: (target) => read([...inspectArgv(target), '--json'], 'brokkr runs inspect', runViewOf),
    inspectHint,
    queue: () => read(['queue', 'list', '--json'], 'brokkr queue list', queueOf),
    muninn: () => read(['runs', 'muninn', 'list', '--json'], 'brokkr runs muninn list', muninnOf),
    realms: () => read(['system', 'realms', '--json'], 'brokkr system realms', realmsOf),
    /**
     * One seat's transcript, by the participant key the run view names. A seat
     * that keeps no transcript (a script seat records `none`) is answered by the
     * readout's own document, read whatever the exit code (`transcriptReadOf`).
     */
    transcript: async (target, seat) => transcriptReadOf(await run(config, [...transcriptArgv(target, seat), '--json']), 'brokkr runs transcript'),
    analytics: (range, realm) => read(['stats', 'analytics', flag('range', range), ...realmOf(realm), '--json'], 'brokkr stats analytics', analyticsOf),
    /** One recipe's state machine and its traffic over the range (the Library's Graph); with `recipe` null, the one Brokkr picks. */
    graph: (realm, recipe, range) => {
      const named = recipe === null ? [] : [flag('recipe', recipe)]
      return read(['stats', 'graph', ...named, ...realmOf(realm), flag('range', range), '--json'], 'brokkr stats graph', graphOf)
    },
    /**
     * `brokkr runs operator retry|stop` or `brokkr runs conclude`, with the reason
     * recorded and, for a stop or a close, how the run ended (`ending`).
     */
    command(target, command, reason, ending = null) {
      const verb = OPERATOR.includes(command) ? ['runs', 'operator', command] : ['runs', 'conclude']
      return run(config, [...verb, ...runOf(target), ...endingArgv(ending), flag('reason', reason)])
    },
    /**
     * `brokkr resume`, detached: it drives the run for as long as the run
     * moves, under the operator's override or else the recipe the run's
     * start recorded (`view.recipe`).
     */
    resume(target, view, name) {
      const source = resumeSource(config.resume, view.recipe)
      const repo = view.worktree === null ? [] : [flag('repo', view.worktree)]
      return launch(config, ['resume', ...runOf(target), source, ...repo, '--no-view'], name)
    },
  }
}
