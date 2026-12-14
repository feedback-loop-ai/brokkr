// A stand-in for the `brokkr` binary. It answers from `script.json` in
// $BROKKR_STUB_DIR and appends each argv it was called with to `calls.ndjson`
// there. A rule answers the first argv whose leading command words match its
// non-flag `match` words exactly (when any are named) and holding every flag;
// its `responses` are used in order, the last one repeating.
import { appendFileSync, existsSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const dir = process.env.BROKKR_STUB_DIR
const argv = process.argv.slice(2)
appendFileSync(join(dir, 'calls.ndjson'), JSON.stringify(argv) + '\n')

const script = JSON.parse(readFileSync(join(dir, 'script.json'), 'utf8'))
const isFlag = (word) => word.startsWith('-')
const argvCommand = argv.filter((word) => !isFlag(word))
const index = script.rules.findIndex((rule) => {
  const command = rule.match.filter((word) => !isFlag(word))
  const flags = rule.match.filter(isFlag)
  if (command.length > 0 && (command.length !== argvCommand.length || command.some((word, i) => argvCommand[i] !== word))) return false
  return flags.every((word) => argv.includes(word))
})
if (index === -1) {
  process.stderr.write(`stub: no rule for ${argv.join(' ')}\n`)
  process.exit(97)
}
// One counter per rule: a fleet's hearths are read at once, and two rules'
// counters must not overwrite each other's read-modify-write.
const countsPath = join(dir, `counts-${index}.json`)
const counts = existsSync(countsPath) ? JSON.parse(readFileSync(countsPath, 'utf8')) : {}
const used = counts[index] ?? 0
counts[index] = used + 1
// A rename is atomic, so a reader never sees the truncate between writes: a
// fleet's hearths are read at once, and one stub must not parse another's half.
const written = `${countsPath}.${process.pid}`
writeFileSync(written, JSON.stringify(counts))
renameSync(written, countsPath)

const responses = script.rules[index].responses
const response = responses[Math.min(used, responses.length - 1)]
if (response.bytes) process.stdout.write('x'.repeat(response.bytes))
if (response.stdout !== undefined) process.stdout.write(response.stdout)
if (response.stderr !== undefined) process.stderr.write(response.stderr)
// Exit by exit code, not process.exit: on macOS a pipe write is asynchronous,
// and process.exit would drop stdout still buffered.
setTimeout(() => (process.exitCode = response.code ?? 0), response.sleep_ms ?? 0)
