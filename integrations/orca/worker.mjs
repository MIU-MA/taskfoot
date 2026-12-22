import { spawn } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { access, lstat, realpath } from 'node:fs/promises'
import { win32 } from 'node:path'

// The CLI embeds the selected local binary and its digest in prepared copies.
// The source plugin keeps its existing, opt-in single-workspace settings.
const prepared = null

const drive = path => typeof path === 'string' && /^[A-Za-z]:[\\/]/.test(path)
  && !path.slice(2).includes(':') && !path.split(/[\\/]/).includes('..')
const normal = path => win32.normalize(path).replace(/[\\/]$/, '').toLowerCase()
const digest = text => createHash('sha256').update(text).digest('hex')

// The launch hook can carry <repoId>::<absolute path> while workspace.list
// returns a stable identity selector. Only accept an alias derived from the
// host's own project id AND local path. Never use the event path for I/O.
function resolveWorkspace(list, id, kind) {
  if (!id || list.truncated) return
  const matches = list.workspaces.filter(w => {
    if (w.id === id) return true
    if (w.kind !== 'worktree' || !w.projectId || !drive(w.path)) return false
    const prefix = w.projectId + '::'
    if (!id.startsWith(prefix)) return false
    const path = id.slice(prefix.length)
    return drive(path) && path.replaceAll('/', '\\') === w.path.replaceAll('/', '\\')
  })
  if (matches.length !== 1) return
  const entry = matches[0]
  if (!entry.id || (kind && kind !== entry.kind) || !drive(entry.path)) return
  if (entry.hostId !== 'local' && !(entry.hostId === null && entry.kind === 'folder')) return
  return entry
}

// Do not touch the workspace or run any executable for unregistered paths.
// This is only a cheap prefilter. Rust verifies the actual grant and NTFS IDs.
async function listed(path) {
  const base = process.env.LOCALAPPDATA
  if (!drive(base)) return false
  const grant = win32.join(base, 'TaskFoot', 'connections', 'orca-' + digest(normal(path)) + '.json')
  try { await access(grant); return true } catch { return false }
}

async function checkBinary(binary, signal) {
  const s = await lstat(binary)
  if (!s.isFile() || s.isSymbolicLink() || s.size !== prepared.bytes ||
      normal(await realpath(binary)) !== normal(binary)) throw new Error('changed binary')
  signal.throwIfAborted()
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(binary, { end: s.size - 1, signal })) hash.update(chunk)
  if (hash.digest('hex') !== prepared.sha256) throw new Error('changed binary')
}

function exchange(child, input) {
  return new Promise((resolve, reject) => {
    let stdout = ''
    child.on('error', reject)
    child.stdin.on('error', reject)
    child.stdout.on('error', reject)
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', chunk => {
      if (stdout.length + chunk.length > 32768) return reject(new Error('hook response too large'))
      stdout += chunk
    })
    child.on('close', code => {
      try {
        if (code !== 0) throw new Error('hook failed')
        resolve(JSON.parse(stdout))
      } catch (err) { reject(err) }
    })
    child.stdin.end(JSON.stringify(input))
  })
}

// Launch shares the original 1.6 s budget with workspace lookup and hashing.
// Completion may need Git (3 s), two scans (6 s each) and two probes (5 s each).
const launchMs = 1600
const registrationMs = 1800
async function invoke(binary, input, deadline = Date.now() + (input.hook_event_name === 'done' ? 30000 : 5000)) {
  const controller = new AbortController()
  let child, timer
  async function run() {
    if (prepared) await checkBinary(binary, controller.signal)
    if (controller.signal.aborted || Date.now() >= deadline) throw new Error('hook timeout')
    // Never use a shell. Only the validated program receives a minimal event.
    const args = prepared ? ['hook', 'orca', '--bound'] : ['hook', 'orca']
    child = spawn(binary, args, {
      cwd: win32.dirname(binary), shell: false, windowsHide: true,
      stdio: ['pipe', 'pipe', 'ignore']
    })
    return exchange(child, input)
  }
  try {
    const timeout = new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error('hook timeout')), Math.max(0, deadline - Date.now()))
    })
    return await Promise.race([run(), timeout])
  } catch (err) {
    // Do not wait for close: a wedged pipe must not stall this terminal's queue.
    controller.abort()
    if (child) {
      child.stdin?.destroy()
      child.stdout?.destroy()
      if (child.exitCode === null && child.signalCode === null) {
        try { child.kill() } catch { /* still release the queue */ }
        child.unref()
      }
    }
    throw err
  } finally {
    clearTimeout(timer)
  }
}

export function register(orca, send) {
  const call = (name, params) => orca.host.call(name, params)
  const keyFor = id => 'terminal-' + digest(id).slice(0, 32)
  const save = (key, value) => call('storage.set', { key, value })
  const queue = new Map()
  function serial(id, action) {
    const next = (queue.get(id) ?? Promise.resolve()).then(action).catch(() => {
      orca.log('TaskFoot 未取得完整的本地记录，已放行。请在项目目录运行 taskfoot connect status。')
    })
    queue.set(id, next)
    void next.then(() => { if (queue.get(id) === next) queue.delete(id) })
    return next
  }

  async function local(id, kind, raw) {
    if (!id) return
    const settings = prepared ?? (await call('settings.get', {})).settings
    const binary = settings.binary
    if (!drive(binary) || win32.basename(binary).toLowerCase() !== 'taskfoot.exe'
        || (!prepared && !drive(settings.workspace))) return
    const list = await call('workspace.list', {})
    const entry = resolveWorkspace(list, id, kind)
    if (!entry || (raw && raw !== id && resolveWorkspace(list, raw) !== entry)) return
    const cwd = win32.normalize(entry.path)
    if (prepared ? !(await listed(cwd)) : normal(cwd) !== normal(settings.workspace)) return
    const bound = digest([normal(cwd), entry.id, normal(binary), prepared?.sha256 ?? ''].join('\n'))
    return { binary, cwd, bound }
  }

  orca.hooks.on('agent.launch.before', (event, next) => {
    if (!event.terminalId) return
    const started = Date.now()
    // A previous completion may still be scanning. Let the host proceed on
    // time, but keep stale-binding removal ordered with other terminal events.
    let expired = false, timer
    const pass = new Promise(resolve => {
      timer = setTimeout(() => { expired = true; resolve() }, registrationMs)
    })
    const pending = serial(event.terminalId, async () => {
      const key = keyFor(event.terminalId)
      // Retire stale bindings even when a terminal is reused outside the grant.
      if ((await call('storage.get', { key })).value) await call('storage.delete', { key })
      if (expired) return
      const original = event.env ?? {}
      if (Object.keys(original).some(k => /^TASKFOOT_(RUN_ID|WORK_DIR)$/i.test(k))) return
      const bind = await local(event.workspaceId, event.workspaceKind)
      if (!bind || expired || Date.now() - started > 1300) return
      const session = randomUUID()
      const result = await send(bind.binary, {
        hook_event_name: prepared && event.agent === 'codex' ? 'codex_launch' : 'start',
        cwd: bind.cwd, session_id: session, turn_id: session
      }, started + launchMs)
      if (!expired && result.guard_warning) {
        orca.log(result.guard_warning === 'low_space'
          ? 'TaskFoot 存储盘余量低于门槛，本次终端保留原环境。请暂缓大批量写入。'
          : 'TaskFoot 存储位置不可用，本次终端保留原环境。')
        return
      }
      if (expired || !result.run_id) return
      const env = result.env
      if (!env || !drive(env.TEMP) || env.TMP !== env.TEMP || !drive(env.TASKFOOT_WORK_DIR)
          || env.TASKFOOT_RUN_ID !== result.run_id || Date.now() - started > launchMs) {
        orca.log('TaskFoot 未及时取得专用目录，保留原环境。此次登记可能未完成。')
        return
      }
      const cache = env.CARGO_TARGET_DIR
      if (cache !== undefined && (!drive(cache) || normal(cache) !== normal(win32.join(win32.dirname(win32.dirname(env.TEMP)), 'cargo')))) {
        orca.log('TaskFoot 无法核对项目缓存位置，本次终端保留原环境。')
        return
      }
      // A Codex TUI may signal "done" several times while starting up, even
      // before the first user prompt. Do not subscribe this terminal to the
      // status fallback when the three matching project hooks own its turns.
      const delegated = result.completion_trigger === 'codex_hooks'
      if (!delegated) {
        await save(key, { session, turn: session, bound: bind.bound, last: started,
          changed: started, done: false })
      }
      if (expired || Date.now() - started > registrationMs) {
        if (!delegated) await call('storage.delete', { key })
        orca.log('TaskFoot 登记超时，本次不接管。')
        return
      }
      // Remove case variants, since TEMP and Temp denote one Windows variable.
      const rest = Object.fromEntries(Object.entries(original).filter(([name]) =>
        !/^(TEMP|TMP)$/i.test(name) && !(cache && /^CARGO_TARGET_DIR$/i.test(name))))
      if (cache) rest.CARGO_TARGET_DIR = cache
      clearTimeout(timer) // once delegated, never race next() against a pass-through
      try {
        return await next({ ...event, env: { ...rest, TEMP: env.TEMP, TMP: env.TMP,
          TASKFOOT_WORK_DIR: env.TASKFOOT_WORK_DIR, TASKFOOT_RUN_ID: result.run_id } })
      } catch (err) {
        if (!delegated) await call('storage.delete', { key })
        throw err
      }
    })
    return Promise.race([pending, pass]).finally(() => clearTimeout(timer))
  })

  orca.events.on('agent.status.changed', event => {
    if (!event.terminalId || !Number.isFinite(event.receivedAt)) return
    const state = event.mainAgent?.state ?? event.state
    if (!['working', 'done'].includes(state)) return
    return serial(event.terminalId, async () => {
      const key = keyFor(event.terminalId)
      const { value: saved } = await call('storage.get', { key })
      const changed = event.mainAgent?.stateStartedAt ?? event.receivedAt
      if (!saved || !Number.isFinite(changed) || event.receivedAt < saved.last
          || changed < saved.changed || (saved.done && changed === saved.changed)) return
      const tag = event.sessionId ? digest(event.sessionId) : saved.tag
      if (saved.tag && tag !== saved.tag) return
      const bind = await local(event.workspaceListId ?? event.workspaceId, undefined, event.workspaceId)
      if (!bind || bind.bound !== saved.bound) return
      const updated = { ...saved, last: event.receivedAt, changed, ...(tag && { tag }) }
      if ((state === 'done') === saved.done) {
        if (updated.last !== saved.last || changed !== saved.changed || tag !== saved.tag) await save(key, updated)
        return
      }
      const turn = state === 'working' ? randomUUID() : saved.turn
      const reply = await send(bind.binary, { hook_event_name: state === 'working' ? 'start' : 'done',
        cwd: bind.cwd, session_id: saved.session, turn_id: turn, outcome: event.mainAgent?.outcome })
      if (prepared && !reply.run_id) {
        await call('storage.delete', { key })
        return
      }
      await save(key, { ...updated, turn, done: state === 'done' })
      if (reply.summary) orca.log(reply.summary)
    })
  })
}

export default function activate(orca) {
  register(orca, invoke)
}
