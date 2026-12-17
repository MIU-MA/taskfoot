// Validate and test the generated worker through Orca's local test runner.
// Never load, install or approve a plugin in a live Orca instance.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'

const [orca, provided] = process.argv.slice(2)
assert.equal(process.platform, 'win32')
assert(orca && isAbsolute(orca) && basename(orca).toLowerCase() === 'orca.exe',
  'node scripts/check-orca-host.mjs <absolute orca.exe> [<absolute taskfoot.exe>]')
const root = dirname(import.meta.dirname)
const target = join(root, 'target')
const cli = provided ? resolve(provided) : join(target, 'release', 'taskfoot.exe')
assert(!fs.lstatSync(target).isSymbolicLink())
assert.equal(dirname(fs.realpathSync.native(target)), fs.realpathSync.native(root))
const local = fs.mkdtempSync(join(target, 'orca-fixture-'))
const identity = fs.lstatSync(local, { bigint: true })
const project = join(local, '测试 workspace')
const test = join(local, 'copy')
const env = { ...process.env, LOCALAPPDATA: local, TEMP: local, TMP: local,
  TASKFOOT_FIXTURE_WORKSPACE: project }
function execute(file, args) {
  const p = spawnSync(file, args, { env, cwd: project, windowsHide: true, encoding: 'utf8' })
  if (p.status !== 0) {
    const result = p.stdout.trim().split('\n{\n  "ok":').at(-1)
    const code = /"code":\s*"([^"]+)"/.exec(result)?.[1]
    throw new Error([basename(file), args[0], args[1], code ?? p.status].join(' '))
  }
  return p.stdout
}
function check(action, dir) {
  const out = execute(orca, ['plugin', action, dir, '--json'])
  const data = JSON.parse(out.slice(out.search(/\{\s*"ok"\s*:/)))
  assert(data.ok)
  if (action === 'test') assert.equal(data.result.code, 0)
  else {
    assert(data.result.valid)
    assert.equal(data.result.plugin.grants.execution, 'trusted-worker')
    assert.deepEqual(data.result.plugin.grants.capabilities.map(c => c.kind),
      ['workspace:read', 'agent:read', 'storage:own'])
  }
  console.log('Orca plugin', action, 'passed')
}

try {
  fs.mkdirSync(project)
  fs.mkdirSync(test)
  execute(cli, ['connect', 'orca', '--prepare'])
  const parent = join(local, 'TaskFoot', 'plugins')
  const entries = fs.readdirSync(parent)
  assert.equal(entries.length, 1)
  assert.match(entries[0], /^[a-f0-9-]{36}$/)
  const pkg = join(parent, entries[0])
  for (const command of ['validate', 'inspect', 'check']) check(command, pkg)
  for (const file of ['worker.mjs', 'orca-plugin.json']) {
    fs.copyFileSync(join(pkg, file), join(test, file), fs.constants.COPYFILE_EXCL)
  }
  fs.copyFileSync(join(root, 'fixtures', 'orca', 'bridge.test.ts'),
    join(test, 'bridge.test.ts'), fs.constants.COPYFILE_EXCL)
  check('test', test)
  const history = JSON.parse(execute(cli, ['history', '--json']))
  assert.equal(history.found, 1)
  assert.equal(history.rows[0].source, 'orca')
  assert.equal(history.rows[0].outcome, 'failed')
  assert.equal(history.rows[0].recoverable_count, 0)
  console.log('PASS   prepared worker, real CLI, synthetic terminal failure, duplicate ignored')
} finally {
  const end = fs.lstatSync(local, { bigint: true })
  if (end.isDirectory() && !end.isSymbolicLink() && end.ino === identity.ino &&
      end.dev === identity.dev && dirname(fs.realpathSync.native(local)) === fs.realpathSync.native(target)) {
    fs.rmSync(local, { recursive: true, maxRetries: 4 })
  }
}
