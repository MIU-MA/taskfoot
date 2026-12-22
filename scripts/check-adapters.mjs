// Offline integration check with synthetic workspace and task events only.
// Run after "cargo build --locked --bin taskfoot --example taskfoot_probe".
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { fixtureEnv, stdio } from './fixture-host.mjs'
import { once } from 'node:events'
import {
  closeSync, copyFileSync, existsSync, ftruncateSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, renameSync,
  realpathSync, rmSync, writeFileSync
} from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath, pathToFileURL } from 'node:url'

const project = dirname(dirname(fileURLToPath(import.meta.url)))
const target = join(project, 'target')
const args = process.argv.slice(2)
const release = args.includes('--release')
const guarded = args.includes('--guard')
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
function run(params, input, code = 0, directory = cwd, options = {}) {
  const p = spawnSync(bin, params, {
    cwd: directory, ...options, windowsHide: true, encoding: 'utf8',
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
  const rightDir = join(local, '合成 peer')
  const blocked = join(local, 'not registered')
  const toolDir = join(local, '可信 工具')
  for (const path of [rightDir, blocked, toolDir]) mkdirSync(path)
  const installed = join(toolDir, 'taskfoot.exe')
  copyFileSync(bin, installed)
  const use = (directory, ...args) => {
    const p = spawnSync(installed, args, { cwd: directory, windowsHide: true, encoding: 'utf8' })
    assert.equal(p.status, 0, p.stderr)
    return p.stdout
  }
  const state = dir => JSON.parse(use(dir, 'connect', 'status', '--json')).orca
  const prepare = dir => use(dir, 'connect', 'orca', '--prepare')
  prepare(cwd)
  prepare(rightDir)
  prepare(cwd)
  const packages = join(local, 'TaskFoot', 'plugins')
  const entries = readdirSync(packages)
  assert.equal(entries.length, 1)
  assert.match(entries[0], /^[0-9a-f-]{36}$/)
  const pkg = join(packages, entries[0])
  const worker = join(pkg, 'worker.mjs')
  const manifest = JSON.parse(readFileSync(join(pkg, 'orca-plugin.json')))
  assert(!manifest.contributes.settings)
  assert.deepEqual(manifest.capabilities.map(x => x.kind), ['workspace:read', 'agent:read', 'storage:own'])
  assert(!readFileSync(worker, 'utf8').includes('合成 work'))
  assert.equal(state(cwd).configuration, 'prepared')
  assert.equal(state(blocked).configuration, 'missing')
  const { default: activate } = await import(pathToFileURL(worker).href)
  activate({
    hooks: { on: (key, fn) => { hooks[key] = fn } },
    events: { on: (key, fn) => { events[key] = fn } },
    log: msg => notes.push(msg),
    host: { async call(method, { key, value }) {
      switch (method) {
        case 'workspace.list': return { workspaces: [
          { id: 'w1', hostId: 'local', path: cwd }, { id: 'w2', hostId: 'local', path: rightDir },
          { id: 'other', hostId: 'local', path: blocked }, { id: 'remote', hostId: 'ssh:test', path: cwd }
        ] }
        case 'storage.set': storage.set(key, value); return {}
        case 'storage.get': return { value: storage.get(key) }
        case 'storage.delete': storage.delete(key); return {}
        default: assert.fail('unexpected API ' + method)
      }
    } }
  })
  const workspace = id => id === 'right' ? 'w2' : 'w1'
  const start = (terminalId, workspaceId = workspace(terminalId)) => hooks['agent.launch.before'](
    { terminalId, workspaceId, command: marker, env: { SENTINEL: marker } }, e => e.env)
  const status = (terminalId, state, t) => events['agent.status.changed']({
    terminalId, workspaceListId: workspace(terminalId), receivedAt: t, state, mainAgent: { state, outcome: 'success' }
  })
  assert.equal(await start('excluded', 'other'), undefined)
  assert.equal(await start('remote', 'remote'), undefined)
  use(rightDir, 'connect', 'orca', '--disable')
  assert.equal(state(rightDir).configuration, 'disabled')
  assert.equal(await start('right'), undefined)
  assert.equal(state(cwd).configuration, 'prepared')
  prepare(rightDir)
  let rightPool
  if (guarded) {
    // The real host can continue, but it must never be given a fallback
    // directory or a misleading receipt when the configured drive is low.
    use(rightDir, 'guard', 'set', '--min-free-gib', '1048576')
    const previous = notes.length
    assert.equal(await start('right'), undefined)
    assert.equal(notes.length, previous + 1)
    assert.match(notes.pop(), /余量低于门槛/)
    assert.equal(cli('history').found, 0)
    const root = join(local, 'external build')
    mkdirSync(root)
    use(rightDir, 'guard', 'set', '--storage', root, '--reuse-cargo')
    const pools = readdirSync(root)
    assert.equal(pools.length, 1)
    assert.match(pools[0], /^TaskFoot-[0-9a-f]{32}$/)
    rightPool = join(root, pools[0])
  }
  const began = performance.now()
  const [left, right] = await Promise.all([start('left'), start('right')])
  const launchTime = Math.round(performance.now() - began)
  assert(left && right, notes.join('\n'))
  assert.notEqual(left.TASKFOOT_RUN_ID, right.TASKFOOT_RUN_ID)
  for (const [i, env] of [left, right].entries()) {
    assert.equal(env.SENTINEL, marker)
    assert.match(env.TASKFOOT_RUN_ID, /^[0-9a-f-]{36}$/)
    const home = rightPool && i ? join(rightPool, env.TASKFOOT_RUN_ID) : runHome(env.TASKFOOT_RUN_ID)
    if (rightPool && i) {
      assert.equal(env.CARGO_TARGET_DIR, join(rightPool, 'cargo'))
      assert(!existsSync(join(runHome(env.TASKFOOT_RUN_ID), 'tmp')))
      setSize(join(env.CARGO_TARGET_DIR, 'synthetic.bin'), 4096)
    } else {
      assert(!('CARGO_TARGET_DIR' in env))
    }
    assert.equal(env.TEMP, join(home, 'tmp'))
    assert.equal(env.TMP, env.TEMP)
    assert.equal(env.TASKFOOT_WORK_DIR, join(home, 'work'))
    const deps = join(env.TEMP, 'node_modules')
    mkdirSync(deps)
    setSize(join(deps, 'test.bin'), [3, 7][i] * mib)
    setSize(join(env.TASKFOOT_WORK_DIR, 'extra.bin'), [1, 4][i] * mib)
  }
  // The same Codex turn gets no second ledger when it inherits this binding.
  for (const hook_event_name of ['UserPromptSubmit', 'Stop']) {
    const p = run(['hook', 'codex'], { hook_event_name, session_id: marker,
      turn_id: 'wrapped', cwd }, 0, cwd, { env: { ...process.env, ...left } })
    assert.deepEqual(JSON.parse(p.stdout), {})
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
  assert.equal(state(cwd).latest.temp_bytes, 12 * mib)
  assert.equal(state(rightDir).latest.temp_bytes, 7 * mib)
  if (guarded) {
    const b = cli('bill', right.TASKFOOT_RUN_ID)
    assert.equal(b.prevention.cache_before_bytes, 0)
    assert.equal(b.prevention.cache_after_bytes, 4096)
    assert.equal(b.closeout.advice, 'keep')
    assert(!JSON.stringify([notes, b]).includes('external build'))
    console.log('Guard  low-space pass-through, only one workspace redirected, cache listed separately')
  }
  // Existing grants must not silently transfer to a replacement directory.
  renameSync(rightDir, join(local, 'moved peer'))
  mkdirSync(rightDir)
  assert.equal(await start('swapped', 'w2'), undefined)
  assert.equal(notes.length, 4)
  // A changed executable must not be started, even under the approved name.
  renameSync(installed, join(toolDir, 'saved.exe'))
  writeFileSync(installed, 'changed fixture', { flag: 'wx' })
  assert.equal(await start('changed'), undefined)
  assert.equal(notes.length, 5)
  assert.equal(cli('history').found, 3)
  console.log('Orca   prepared worker, 2 projects, 3 snapshots, no duplicate Codex turn, ' +
    'disabled/remote/replaced refused, parallel launch ' + launchTime + ' ms')
}

function checkCodex() {
  const event = (name, turn) => JSON.parse(run(['hook', 'codex'], {
    hook_event_name: name, session_id: 'session', turn_id: turn, cwd,
    prompt: marker, transcript_path: marker, last_assistant_message: marker
  }).stdout)
  let pool
  for (let i = 0; i < 3; ++i) {
    if (guarded && i === 2) {
      const root = join(local, 'external Codex')
      mkdirSync(root)
      cli('guard', 'set', '--storage', root, '--reuse-cargo')
      pool = join(root, readdirSync(root)[0])
    }
    const input = event('UserPromptSubmit', String(i))
    const id = input.hookSpecificOutput.additionalContext.match(/[a-f0-9-]{36}/)[0]
    const home = pool ? join(pool, id) : runHome(id)
    if (pool) {
      assert(input.hookSpecificOutput.additionalContext.includes('CARGO_TARGET_DIR'))
      assert(!JSON.stringify(input).includes('external Codex'))
      assert(!existsSync(join(runHome(id), 'tmp')))
    }
    if (i !== 1) {
      setSize(join(home, 'tmp', 'one.bin'), i ? 23 * mib : 4 * mib)
      setSize(join(home, 'work', 'two.bin'), i ? 12 * mib : 2 * mib)
    }
    const done = event(i === 1 ? 'Interrupt' : 'Stop', String(i))
    assert(done.systemMessage.includes(id))
    assert.deepEqual(event('Stop', String(i)), {})
    const bill = cli('bill', id)
    assert.equal(bill.source, 'codex')
    assert.equal(bill.outcome, i === 1 ? 'interrupted' : 'stopped')
    assert.equal(bill.recoverable_count, 0)
    assert.equal(bill.cpu_ms, null)
    if (pool) {
      assert.equal(bill.temp.logical_bytes, 23 * mib)
      assert.equal(bill.prevention.relocated, true)
      assert(!JSON.stringify([done, bill]).includes('external Codex'))
      cli('guard', 'off')
    }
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
  const host = spawn(exe, stdio, {
    cwd, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
    env: fixtureEnv(home, local, local)
  })
  // Wait for the app-server itself. Other child tools can outlive its pipe.
  const exited = once(host, 'exit')
  const reader = createInterface({ input: host.stdout })
  const send = msg => host.stdin.write(JSON.stringify(msg) + '\n')
  const timer = setTimeout(() => host.stdin.end(), 15000)
  let answer
  try {
    send({ id: 1, method: 'initialize', params: { clientInfo: { name: 'taskfoot_test', title: 'TaskFoot', version: '0.3.49' }, capabilities: { experimentalApi: true } } })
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
    await exited
    reader.close()
    host.stdout.destroy()
  }
  assert(answer?.data, 'no hook listing received')
  const list = answer.data.flatMap(entry => entry.hooks)
  console.log('Codex  hooks/list', list.map(x => [x.eventName, x.trustStatus].join(' ')).join(', '))
  assert.deepEqual(list.map(x => x.eventName).sort(), ['interrupt', 'stop', 'userPromptSubmit'])
}
try {
  for (const key of ['LOCALAPPDATA', 'TEMP', 'TMP']) process.env[key] = local
  process.env.TASKFOOT_GROWTH = '1'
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
  const book = readFileSync(join(local, 'TaskFoot', 'space', 'growth-v1.json'), 'utf8')
  assert(!book.includes(marker) && !book.includes('合成 work') && !book.includes('node_modules'))
  const {samples} = JSON.parse(book)
  assert.equal(samples.length, 18)
  for (const {run_id} of all.rows) {
    assert.deepEqual(samples.filter(p => p.run_id === run_id).map(p => p.phase), ['start','end'])
  }
  const today = cli('space', '--today').today
  assert.equal(today.observations, samples.filter(s => s.day === today.day).length)
  if (today.observations === 18) assert.equal(today.latest_pair.run_id, success.run_id)
  console.log('Space  9 bills, 18 observations, one pair per run, no extra event on replay')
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
