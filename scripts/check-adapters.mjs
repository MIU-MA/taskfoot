// Offline integration check with synthetic workspace and task events only.
// Run after "cargo build --locked --bin taskfoot --example taskfoot_probe".
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import {
  closeSync, existsSync, ftruncateSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync,
  realpathSync, rmSync, writeFileSync
} from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import activate from '../integrations/orca/worker.mjs'

const project = dirname(dirname(fileURLToPath(import.meta.url)))
const target = join(project, 'target')
const args = process.argv.slice(2)
const release = args.includes('--release')
const bin = join(target, release ? 'release' : 'debug', 'taskfoot.exe')
const probe = join(dirname(bin), 'examples', 'taskfoot_probe.exe')
const sample = args.includes('--sample') && resolve(args[args.indexOf('--sample') + 1])
const codex = args.includes('--codex') && resolve(args[args.indexOf('--codex') + 1])
assert.equal(process.platform, 'win32')
assert(lstatSync(target).isDirectory() && !lstatSync(target).isSymbolicLink())
assert.equal(dirname(realpathSync.native(target)), realpathSync.native(project))
assert(lstatSync(bin).isFile())
assert(lstatSync(probe).isFile())
const local = mkdtempSync(join(target, 'adapter-'))
const rootID = lstatSync(local, { bigint: true })
const cwd = join(local, '合成 work')
const marker = 'FIXTURE_NOT_A_REAL_PROMPT_3985'
const mib = 1024 * 1024
const notes = []
const storage = new Map()
const hooks = {}, events = {}
const runHome = id => join(local, 'TaskFoot', 'runs', id)
function setSize(path, bytes) {
  const fd = openSync(path, 'wx')
  try { ftruncateSync(fd, bytes) } finally { closeSync(fd) }
}
function run(params, input, code = 0) {
  const p = spawnSync(bin, params, {
    cwd, windowsHide: true, encoding: 'utf8',
    input: input && JSON.stringify(input)
  })
  assert.equal(p.status, code, p.stderr || p.error?.message)
  assert(!p.stdout.includes(marker) && !p.stderr.includes(marker))
  return p
}
function cli(...args) { return JSON.parse(run([...args, '--json']).stdout) }
function command(label, options, code = 0) {
  const result = run(['run', '--label', label, '--', probe, ...options], null, code)
  const id = result.stderr.match(/[a-f0-9-]{36}/)[0]
  return cli('bill', id)
}
async function checkOrca() {
  // The actual plugin worker and executable are used unmodified. Substitute
  // only the Orca host, workspace, event inputs and private plugin storage.
  activate({
    hooks: { on: (key, fn) => { hooks[key] = fn } },
    events: { on: (key, fn) => { events[key] = fn } },
    log: msg => notes.push(msg),
    host: { async call(method, { key, value }) {
      switch (method) {
        case 'settings.get': return { settings: { binary: bin, workspace: cwd } }
        case 'workspace.list': return { workspaces: [{ id: 'w1', hostId: 'local', path: cwd }] }
        case 'storage.set': storage.set(key, value); return {}
        case 'storage.get': return { value: storage.get(key) }
        case 'storage.delete': storage.delete(key); return {}
        default: assert.fail('unexpected API ' + method)
      }
    } }
  })
  const start = terminalId => hooks['agent.launch.before'](
    { terminalId, workspaceId: 'w1', command: marker, env: { SENTINEL: marker } }, e => e.env)
  const status = (terminalId, state, t) => events['agent.status.changed']({
    terminalId, workspaceListId: 'w1', receivedAt: t, state, mainAgent: { state, outcome: 'success' }
  })
  const [left, right] = await Promise.all([start('left'), start('right')])
  assert(left && right, notes.join('\n'))
  assert.notEqual(left.TASKFOOT_RUN_ID, right.TASKFOOT_RUN_ID)
  for (const [i, env] of [left, right].entries()) {
    assert.equal(env.SENTINEL, marker)
    assert.match(env.TASKFOOT_RUN_ID, /^[0-9a-f-]{36}$/)
    const home = runHome(env.TASKFOOT_RUN_ID)
    assert.equal(env.TEMP, join(home, 'tmp'))
    assert.equal(env.TMP, env.TEMP)
    assert.equal(env.TASKFOOT_WORK_DIR, join(home, 'work'))
    const deps = join(env.TEMP, 'node_modules')
    mkdirSync(deps)
    setSize(join(deps, 'test.bin'), [3, 7][i] * mib)
    setSize(join(env.TASKFOOT_WORK_DIR, 'extra.bin'), [1, 4][i] * mib)
  }
  const before = Date.now()
  await Promise.all([status('left', 'done', before), status('right', 'done', before)])
  await status('left', 'working', before + 1)
  setSize(join(left.TEMP, 'second.bin'), 9 * mib)
  await status('left', 'done', before + 2)
  await status('left', 'done', before + 3)
  assert.equal(notes.length, 3)
  assert(!JSON.stringify([notes, [...storage]]).includes(marker))
  const rows = cli('history').rows
  assert.equal(rows.length, 3)
  assert.deepEqual(rows.map(x => x.temp.logical_bytes / mib).sort((a, b) => a - b), [3, 7, 12])
  assert(rows.every(x => x.remaining == null && x.scope === 'session_snapshot'))
  assert.equal(cli('bill', left.TASKFOOT_RUN_ID).temp.logical_bytes, 3 * mib)
  console.log('Orca   two terminals, three snapshots, duplicate done ignored')
}

function checkCodex() {
  const event = (name, turn) => JSON.parse(run(['hook', 'codex'], {
    hook_event_name: name, session_id: 'session', turn_id: turn, cwd,
    prompt: marker, transcript_path: marker, last_assistant_message: marker
  }).stdout)
  for (let i = 0; i < 3; ++i) {
    const input = event('UserPromptSubmit', String(i))
    const id = input.hookSpecificOutput.additionalContext.match(/[a-f0-9-]{36}/)[0]
    if (i !== 1) {
      setSize(join(runHome(id), 'tmp', 'one.bin'), i ? 23 * mib : 4 * mib)
      setSize(join(runHome(id), 'work', 'two.bin'), i ? 12 * mib : 2 * mib)
    }
    const done = event(i === 1 ? 'Interrupt' : 'Stop', String(i))
    assert(done.systemMessage.includes(id))
    assert.deepEqual(event('Stop', String(i)), {})
    const bill = cli('bill', id)
    assert.equal(bill.source, 'codex')
    assert.equal(bill.outcome, i === 1 ? 'interrupted' : 'stopped')
    assert.equal(bill.recoverable_count, 0)
    assert.equal(bill.cpu_ms, null)
  }
  console.log('Codex  three submitted turns, Stop and Interrupt, no prompt in history')
}

async function checkDiscovery(exe) {
  // Ask only for hook metadata over stdio. No thread, prompt, account,
  // workspace approvals, permission grants or trust decisions are created.
  const home = join(local, 'codex-test-home')
  mkdirSync(home)
  const preview = run(['connect', 'codex']).stdout
  writeFileSync(join(home, 'hooks.json'), preview, { flag: 'wx' })
  const host = spawn(exe, ['app-server', '--stdio'], {
    cwd, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
    env: { CODEX_HOME: home, SystemRoot: process.env.SystemRoot, PATH: process.env.PATH,
      TEMP: local, TMP: local, USERPROFILE: home, LOCALAPPDATA: local, APPDATA: local }
  })
  const closed = once(host, 'close')
  const reader = createInterface({ input: host.stdout })
  const send = msg => host.stdin.write(JSON.stringify(msg) + '\n')
  const timer = setTimeout(() => host.stdin.end(), 15000)
  let answer
  try {
    send({ id: 1, method: 'initialize', params: { clientInfo: { name: 'taskfoot_test', title: 'TaskFoot', version: '0.3.10' }, capabilities: { experimentalApi: true } } })
    for await (const line of reader) {
      const item = JSON.parse(line)
      if (item.id === 1) {
        assert(item.result, 'app-server initialization failed')
        send({ method: 'initialized', params: {} })
        send({ id: 2, method: 'hooks/list', params: { cwds: [cwd] } })
      } else if (item.id === 2) {
        answer = item.result
        break
      }
    }
  } finally {
    clearTimeout(timer)
    host.stdin.end()
    await closed
  }
  assert(answer?.data, 'no hook listing received')
  const list = answer.data.flatMap(entry => entry.hooks)
  console.log('Codex  hooks/list', list.map(x => [x.eventName, x.trustStatus].join(' ')).join(', '))
  assert.deepEqual(list.map(x => x.eventName).sort(), ['interrupt', 'stop', 'userPromptSubmit'])
}
try {
  for (const key of ['LOCALAPPDATA', 'TEMP', 'TMP']) process.env[key] = local
  mkdirSync(cwd)
  await checkOrca()
  checkCodex()
  if (codex) await checkDiscovery(codex)
  const live = command('测试服务器', ['--file', 'node_modules/helper.js', String(16 * mib),
    '--child-ms', '5000', '--signal'])
  assert.equal(live.remaining, 1)
  assert(live.holds.includes('live_descendant'))
  const failure = command('构建失败演示', ['--file', 'partial.bin', String(5 * mib), '--exit', '7'], 7)
  assert.equal(failure.exit_code, 7)
  const success = command('前端依赖检查', [
    '--file', 'test/node_modules/.vite/deps/_metadata.json', '24',
    '--file', 'test/node_modules/.vite/deps/chunk-test.js', String(9 * mib - 24),
    '--file', 'test/node_modules/dep.js', String(7 * mib),
    '--file', 'scratch.bin', String(mib),
    '--work-file', 'outputs/result.bin', String(6 * mib)
  ])
  assert.equal(success.recoverable_count, 1)
  const all = cli('history')
  assert.equal(all.found, 9)
  assert.equal(all.invalid, 0)
  assert(existsSync(join(runHome(live.run_id), 'tmp', 'child-finished')))
  for (const {run_id} of all.rows) {
    for (const name of ['started.json', 'context.json', 'bill.json']) {
      const raw = readFileSync(join(runHome(run_id), name), 'utf8')
      assert(!raw.includes(marker) && !raw.includes('合成 work'))
    }
  }
  if (sample) {
    assert.equal(cli('dashboard', '--out', sample).rows, 9)
    const html = readFileSync(sample, 'utf8')
    assert(!html.includes(marker) && !html.includes('合成 work') && !html.includes('node_modules'))
    console.log('HTML   9 synthetic records written to', basename(sample))
  }
  console.log('PASS   events, process boundary, billing and privacy')
} finally {
  const end = lstatSync(local, { bigint: true })
  if (!end.isSymbolicLink() && end.isDirectory() && end.ino === rootID.ino && end.dev === rootID.dev
      && dirname(realpathSync.native(local)) === realpathSync.native(target)) {
    rmSync(local, { recursive: true, maxRetries: 4 })
  }
}
