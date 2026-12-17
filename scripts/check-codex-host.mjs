// Windows integration fixture. No account, production home, remote model or tools.
// Exercise the installed Codex app-server against a fixed loopback SSE response.
// Only the exact three commands for our newly copied test binary may run.
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import fs from 'node:fs'
import { fixtureEnv, stdio } from './fixture-host.mjs'
import { createServer } from 'node:http'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'

assert.equal(process.platform, 'win32')
const [exe, optionalCli] = process.argv.slice(2)
assert(exe && isAbsolute(exe) && basename(exe).toLowerCase() === 'codex.exe',
  'node scripts/check-codex-host.mjs <absolute codex.exe> [<absolute taskfoot.exe>]')
const root = dirname(import.meta.dirname)
const target = join(root, 'target')
const cli = optionalCli ? resolve(optionalCli) : join(target, 'release', 'taskfoot.exe')
function plain(path, directory = true) {
  const f = fs.lstatSync(path, { bigint: true })
  assert(!f.isSymbolicLink() && (directory ? f.isDirectory() : f.isFile()))
  return f
}
plain(exe, false)
plain(cli, false)
plain(target)
assert.equal(dirname(fs.realpathSync.native(target)), fs.realpathSync.native(root))
const base = fs.mkdtempSync(join(target, 'codex-fixture-'))
const identity = plain(base)
const home = join(base, 'home')
const profile = join(base, 'profile')
const cwd = join(base, '测试 project')
const bin = join(base, "工具 (x64) & Dev's", 'taskfoot.exe')
for (const dir of [home, profile, cwd, dirname(bin)]) fs.mkdirSync(dir)
fs.copyFileSync(cli, bin, fs.constants.COPYFILE_EXCL)
const config = join(home, 'config.toml')
const marker = 'TASKFOOT_PRIVATE_FIXTURE_460'
const env = fixtureEnv(home, profile, base)
function run(file, args) {
  const p = spawnSync(file, args, { cwd, windowsHide: true, encoding: 'utf8', env })
  assert.equal(p.status, 0, basename(file) + ' failed')
  return p.stdout
}
const status = () => JSON.parse(run(bin, ['connect', 'status', '--json'])).codex

let outer
let requests = 0
let interrupt
let failure
const stub = createServer((req, res) => {
  req.resume()
  if (req.method !== 'POST' || req.url !== '/v1/responses') {
    res.writeHead(404).end()
    return
  }
  try {
    // Look up the run without reading or storing the request body.
    const snapshot = JSON.parse(run(bin, ['connect', 'status', '--json']))
    const event = outer ? snapshot.orca.latest : snapshot.codex.latest
    if (outer) {
      assert.equal(snapshot.codex.latest.outcome, 'interrupted')
      assert.equal(event.run_id, outer.run_id)
    }
    assert.equal(event.outcome, 'unfinished')
    assert.match(event.run_id, /^[0-9a-f-]{36}$/)
    if (++requests === 2) {
      interrupt()
      return
    }
    assert.equal(requests, outer ? 3 : 1)
    let dir = profile
    for (const item of ['TaskFoot', 'runs', event.run_id, 'tmp']) {
      dir = join(dir, item)
      plain(dir)
    }
    // The fixture writes the sample, never the model or a tool call.
    fs.writeFileSync(join(dir, 'test.bin'), Buffer.alloc(outer ? 1048576 : 377), { flag: 'wx' })
    if (outer) {
      assert.equal(dir, outer.env.TEMP)
      assert.equal(snapshot.orca.latest.completion_trigger, 'codex_hooks')
      const work = join(dirname(dir), 'work')
      plain(work)
      assert.equal(outer.env.TASKFOOT_WORK_DIR, work)
      fs.writeFileSync(join(work, 'work.bin'), Buffer.alloc(4096), { flag: 'wx' })
    }
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    const out = (type, data) => res.write('event: ' + type + '\ndata: ' +
      JSON.stringify({ type, ...data }) + '\n\n')
    const item = { type: 'message', id: 'msg1', role: 'assistant', phase: 'final_answer',
      status: 'completed', content: [{ type: 'output_text', text: 'OK' }] }
    out('response.created', { response: { id: 'resp1', status: 'in_progress', output: [] } })
    out('response.output_item.done', { item, output_index: 0 })
    out('response.completed', { response: { id: 'resp1', status: 'completed', output: [item],
      usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } })
    res.end()
  } catch (err) {
    failure = err
    res.writeHead(500).end()
  }
})

async function exercise(discover) {
  const host = spawn(exe, stdio, { cwd, env: { ...env, ...outer?.env }, windowsHide: true,
    stdio: ['pipe', 'pipe', 'ignore'] })
  // Wait for the app-server itself. Other child tools can outlive its pipe.
  const exited = once(host, 'exit')
  const lines = createInterface({ input: host.stdout })
  const send = (id, method, params) => host.stdin.write(JSON.stringify({ id, method, params }) + '\n')
  const guard = setTimeout(() => { host.stdin.end(); lines.close() }, 30000)
  let threadId
  let n = 0
  let reviewed = false
  const events = []
  const prompt = () => send(4 + n, 'turn/start', { threadId, input: [
    { type: 'text', text: marker, text_elements: [] }
  ] })
  try {
    send(1, 'initialize', { clientInfo: { name: 'taskfoot_fixture', title: 'test', version: '1' },
      capabilities: { experimentalApi: true } })
    for await (const line of lines) {
      if (failure) throw failure
      const m = JSON.parse(line)
      assert(!m.error, 'fixture request rejected')
      if (m.id === 1) {
        send(undefined, 'initialized', {})
        send(2, 'hooks/list', { cwds: [cwd] })
      } else if (m.id === 2) {
        const { errors, hooks } = m.result.data[0]
        assert.equal(errors.length, 0)
        assert.deepEqual(hooks.map(h => h.eventName).sort(), ['interrupt', 'stop', 'userPromptSubmit'])
        for (const h of hooks) {
          assert.equal(h.source, 'project')
          assert.equal(h.sourcePath, join(cwd, '.codex', 'hooks.json'))
          assert.equal(h.command, "& '" + bin.replaceAll("'", "''") + "' hook codex")
          assert.equal(h.trustStatus, discover ? 'untrusted' : 'trusted')
        }
        if (discover) {
          // Model a user's approval in this fresh fixture only. Never write to
          // an installed home, use a bypass flag or approve any other command.
          plain(config, false)
          assert.equal(fs.realpathSync.native(home), join(fs.realpathSync.native(base), 'home'))
          for (const h of hooks) {
            fs.appendFileSync(config, '\n[hooks.state.' + JSON.stringify(h.key) +
              ']\ntrusted_hash=' + JSON.stringify(h.currentHash) + '\n')
          }
          reviewed = true
          break
        }
        send(3, 'thread/start', { cwd, sandbox: 'read-only', approvalPolicy: 'never', ephemeral: true,
          modelProvider: 'fixture', model: 'gpt-5.4', allowProviderModelFallback: false,
          baseInstructions: 'Offline fixture. No tools.' })
      } else if (m.id === 3) {
        threadId = m.result.thread.id
        prompt()
      } else if (m.method === 'turn/started') {
        interrupt = () => send(6, 'turn/interrupt', { threadId, turnId: m.params.turn.id })
      } else if (m.method === 'hook/completed') {
        const { eventName, durationMs, status } = m.params.run
        assert.equal(status, 'completed', eventName)
        events.push(eventName)
        console.log(eventName, status, durationMs, 'ms')
      } else if (m.method === 'turn/completed') {
        assert.equal(m.params.turn.status, n ? 'interrupted' : 'completed')
        if (++n === 2 || outer) break
        prompt()
      }
    }
    if (discover) assert(reviewed)
    else if (outer) assert.deepEqual(events, ['userPromptSubmit', 'stop'])
    else assert.deepEqual(events, ['userPromptSubmit', 'stop', 'userPromptSubmit', 'interrupt'])
  } finally {
    clearTimeout(guard)
    host.stdin.end()
    await exited
    lines.close()
    host.stdout.destroy()
  }
}

try {
  run('git.exe', ['init', '--template=', '-q'])
  run(bin, ['connect', 'codex', '--install'])
  assert.equal(status().configuration, 'ready')
  stub.listen(0, '127.0.0.1')
  await once(stub, 'listening')
  fs.writeFileSync(config, [
    'model="gpt-5.4"', 'model_provider="fixture"', 'check_for_update_on_startup=false',
    '[model_providers.fixture]', 'name="Fixture"',
    'base_url="http://127.0.0.1:' + stub.address().port + '/v1"', 'wire_api="responses"',
    'request_max_retries=0', 'stream_max_retries=0', 'stream_idle_timeout_ms=5000',
    '[analytics]', 'enabled=false', '[projects.' + JSON.stringify(cwd) + ']',
    'trust_level="trusted"', ''
  ].join('\n'), { flag: 'wx' })
  await exercise(true)
  await exercise(false)
  assert.equal(requests, 2)
  const history = JSON.parse(run(bin, ['history', '--json']))
  assert.equal(history.found, 2)
  assert.equal(history.invalid, 0)
  assert.deepEqual(history.rows.map(r => r.outcome), ['interrupted', 'stopped'])
  assert.equal(history.rows[0].temp, null)
  assert.equal(history.rows[1].temp.logical_bytes, 377)
  assert.equal(status().latest.run_id, history.rows[0].run_id)
  for (const row of history.rows) {
    assert.equal(row.recoverable_count, 0)
    assert.equal(row.source, 'codex')
    for (const name of ['started.json', 'context.json', 'bill.json']) {
      const data = fs.readFileSync(join(profile, 'TaskFoot', 'runs', row.run_id, name), 'utf8')
      assert(!data.includes(marker) && !data.includes('测试 project'))
    }
  }
  console.log('PASS   real app-server, project discovery and review, completion and interrupt, 377 B')

  // Exercise the unmodified installed-format worker. Only Orca's host calls
  // and terminal states are synthetic. Pass its actual launch environment to
  // the real app-server, without forwarding account data or the login profile.
  run(bin, ['connect', 'orca', '--prepare'])
  const plugins = join(profile, 'TaskFoot', 'plugins')
  const entries = fs.readdirSync(plugins)
  assert.equal(entries.length, 1)
  const path = join(plugins, entries[0], 'worker.mjs')
  plain(path, false)
  const { default: activate } = await import(pathToFileURL(path).href)
  const id = 'identity:wt2:local:synthetic'
  const workspaceId = 'example::' + cwd.replaceAll('\\', '/')
  const terminalId = 'test-terminal'
  const hooks = {}, events = {}, storage = new Map(), notes = []
  activate({
    hooks: { on: (name, fn) => { hooks[name] = fn } },
    events: { on: (name, fn) => { events[name] = fn } },
    log: text => notes.push(text),
    host: { async call(name, { key, value }) {
      switch (name) {
        case 'workspace.list': return { truncated: false, workspaces: [
          { id, projectId: 'example', hostId: 'local', path: cwd, kind: 'worktree' }
        ] }
        case 'storage.set': storage.set(key, value); return {}
        case 'storage.get': return { value: storage.get(key) }
        case 'storage.delete': storage.delete(key); return {}
        default: assert.fail('unknown host request')
      }
    } }
  })
  const prev = process.env
  try {
    process.env = env
    const launch = await hooks['agent.launch.before']({
      terminalId, agent: 'codex', workspaceId, workspaceKind: 'worktree', command: marker, env: {}
    }, e => e)
    assert(launch?.env.TASKFOOT_RUN_ID, notes.join('\n'))
    outer = { run_id: launch.env.TASKFOOT_RUN_ID, env: launch.env }
    const now = Date.now()
    const statusChange = (state, elapsed) => events['agent.status.changed']({
      terminalId, workspaceId, workspaceListId: id, state, receivedAt: now + elapsed,
      mainAgent: { state, stateStartedAt: now + elapsed }
    })
    // Observed on Windows during a single TUI startup, before the first
    // prompt finished. Neither provisional "done" can end a user turn.
    for (const [state, ms] of [['working', 0], ['done', 5123], ['working', 5548],
      ['done', 10485], ['working', 10887]]) await statusChange(state, ms)
    const interim = JSON.parse(run(bin, ['history', '--json']))
    assert.equal(interim.found, 3)
    assert.equal(interim.rows[0].outcome, 'unfinished')
    await exercise(false)
    await statusChange('done', 21037)
    await statusChange('done', 21038)
    assert.equal(notes.length, 0)
  } finally {
    process.env = prev
  }
  const final = JSON.parse(run(bin, ['history', '--json']))
  assert.equal(final.found, 3)
  assert.equal(final.rows[0].source, 'orca')
  assert.equal(final.rows[0].outcome, 'stopped')
  assert.equal(final.rows[0].run_id, outer.run_id)
  assert.equal(final.rows[0].work.logical_bytes, 4096)
  const temp = final.rows[0].temp.logical_bytes
  assert(temp >= 1048576)
  assert.equal(final.rows[0].recoverable_count, 0)
  assert.equal(JSON.parse(run(bin, ['bill', outer.run_id, '--json'])).codex_turns, true)
  assert.equal(requests, 3)
  console.log('PASS   two early terminal completions ignored, one Orca bill from actual Codex callbacks,',
    temp, 'B temp, 4096 B work')
} finally {
  stub.closeAllConnections()
  stub.close()
  const end = plain(base)
  if (end.ino === identity.ino && end.dev === identity.dev &&
      dirname(fs.realpathSync.native(base)) === fs.realpathSync.native(target)) {
    // Node removes symlinks and junctions themselves, never their targets.
    fs.rmSync(base, { recursive: true, maxRetries: 4 })
  }
}
