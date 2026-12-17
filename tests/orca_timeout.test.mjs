// Run with node --test tests/orca_timeout.test.mjs. The host is synthetic.
// Only the current Node executable is launched, never a configured binary.
import assert from 'node:assert/strict'
import childProcess from 'node:child_process'
import { syncBuiltinESMExports } from 'node:module'
import test from 'node:test'
import activate from '../integrations/orca/worker.mjs'

const workspace = 'D:\\fixture'
const binary = workspace + '\\taskfoot.exe'
const event = { terminalId: 't', workspaceId: 'w', workspaceKind: 'folder', env: { TEMP: 'old' } }
const reply = { run_id: 'fixture', env: {
  TEMP: workspace + '\\tmp', TMP: workspace + '\\tmp',
  TASKFOOT_RUN_ID: 'fixture', TASKFOOT_WORK_DIR: workspace + '\\work'
} }
const ok = 'process.stdin.resume(); process.stdin.on("end", () => console.log(' +
  JSON.stringify(JSON.stringify(reply)) + '))'
// Finite fallback even if the production timeout regresses.
const hang = 'process.stdin.resume(); setTimeout(() => process.exit(1), 5500)'

function fixture(t, scripts) {
  const children = [], storage = new Map(), logs = []
  const original = childProcess.spawn
  const mock = t.mock.method(childProcess, 'spawn', (exe, args, options) => {
    assert.equal(exe, binary)
    assert.deepEqual(args, ['hook', 'orca'])
    assert.equal(options.shell, false)
    const script = scripts.shift()
    assert.ok(script)
    const child = original(process.execPath, ['-e', script], { ...options, cwd: process.cwd() })
    const closed = new Promise(resolve => child.once('close', resolve))
    children.push({ child, closed })
    return child
  })
  syncBuiltinESMExports()
  t.after(() => { mock.mock.restore(); syncBuiltinESMExports() })
  let hook, status
  activate({
    hooks: { on: (_, fn) => { hook = fn } },
    events: { on: (_, fn) => { status = fn } },
    log: message => logs.push(message),
    host: { async call(method, { key, value }) {
      switch (method) {
        case 'settings.get': return { settings: { binary, workspace } }
        case 'workspace.list': return { workspaces: [{ id: 'w', kind: 'folder', path: workspace, hostId: 'local' }] }
        case 'storage.get': return { value: storage.get(key) }
        case 'storage.set': storage.set(key, value); return {}
        case 'storage.delete': storage.delete(key); return {}
        default: assert.fail(method)
      }
    } }
  })
  return { children, storage, logs, launch: () => hook(event, updated => updated.env),
    done: () => status({ ...event, state: 'done', receivedAt: Date.now() + 1 }) }
}

test('a stalled launch is stopped without changing the environment or blocking the next launch', async t => {
  const f = fixture(t, [hang, ok])
  const start = performance.now()
  assert.equal(await f.launch(), undefined)
  assert.ok(performance.now() - start < 4000, 'launch waited for the hung process')
  assert.equal(f.children.length, 1)
  assert.equal(f.children[0].child.killed, true)
  await f.children[0].closed
  assert.equal(f.storage.size, 0)
  assert.deepEqual(event.env, { TEMP: 'old' })
  assert.deepEqual(await f.launch(), reply.env)
  assert.equal(f.storage.size, 1)
  assert.equal(f.logs.length, 1)
  assert.equal(f.children[1].child.killed, false)
})

test('an oversized response stops the sender and leaves the terminal queue usable', async t => {
  const f = fixture(t, ['process.stdout.write("x".repeat(33000));' + hang, ok])
  assert.equal(await f.launch(), undefined)
  assert.equal(f.children[0].child.killed, true)
  await f.children[0].closed
  assert.deepEqual(await f.launch(), reply.env)
  assert.equal(f.logs.length, 1)
})

test('a launch behind a stalled completion passes through without a late environment change', async t => {
  const f = fixture(t, [ok, hang, ok])
  assert.deepEqual(await f.launch(), reply.env)
  // Keep real child processes and the launch deadline. Shorten only the much
  // longer completion timer so a regression does not cost 30 seconds per test.
  const nativeTimer = globalThis.setTimeout
  let budget
  t.mock.method(globalThis, 'setTimeout', (fn, delay, ...args) => {
    if (delay > 5000) {
      budget = delay
      delay = 3000
    }
    return nativeTimer(fn, delay, ...args)
  })
  const completion = f.done()
  assert.equal(await f.launch(), undefined)
  assert.ok(budget >= 25000 && budget <= 30000)
  assert.equal(f.children[1].child.killed, false, 'new launch waited for old completion')
  await completion
  assert.equal(f.children[1].child.killed, true)
  await f.children[1].closed
  assert.deepEqual(await f.launch(), reply.env)
  assert.equal(f.children.length, 3)
  assert.equal(f.logs.length, 1)
})
