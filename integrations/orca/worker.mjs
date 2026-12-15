import { spawn } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { win32 } from 'node:path'

// The launch event includes a shell command. Do not forward or store it.
// Launch only the configured absolute binary, with two fixed arguments.
function invoke(binary, input) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, ['hook', 'orca'], {
      cwd: win32.dirname(binary), shell: false, windowsHide: true,
      stdio: ['pipe', 'pipe', 'ignore']
    })
    let stdout = ''
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', chunk => {
      if (stdout.length < 32768) stdout += chunk
    })
    child.on('error', reject)
    child.stdin.on('error', reject)
    child.on('close', code => {
      try {
        if (code !== 0 || stdout.length > 32768) throw new Error('hook failed')
        resolve(JSON.parse(stdout))
      } catch (err) { reject(err) }
    })
    child.stdin.end(JSON.stringify(input))
  })
}

const drive = path => typeof path === 'string' && /^[A-Za-z]:[\\/]/.test(path)
  && !path.slice(2).includes(':') && !path.split(/[\\/]/).includes('..')
const normal = path => win32.normalize(path).replace(/[\\/]$/, '').toLowerCase()
const digest = text => createHash('sha256').update(text).digest('hex')

export function register(orca, send) {
  const call = (name, params) => orca.host.call(name, params)
  const keyFor = id => 'terminal-' + digest(id).slice(0, 32)
  const save = (key, value) => call('storage.set', { key, value })
  const queue = new Map()
  function serial(id, action) {
    const next = (queue.get(id) ?? Promise.resolve()).then(action).catch(() => {
      orca.log('TaskFoot 未取得完整的本地记录，已放行。')
    })
    queue.set(id, next)
    void next.then(() => { if (queue.get(id) === next) queue.delete(id) })
    return next
  }
  async function local(id) {
    if (!id) return
    const { settings } = await call('settings.get', {})
    const binary = settings.binary
    if (!drive(binary) || win32.basename(binary).toLowerCase() !== 'taskfoot.exe'
        || !drive(settings.workspace)) return
    const { workspaces } = await call('workspace.list', {})
    const entry = workspaces.find(w => w.id === id)
    if (!entry || (entry.hostId !== 'local' && entry.hostId !== null)
        || !drive(entry.path) || normal(entry.path) !== normal(settings.workspace)) return
    return { binary, cwd: entry.path, bound: digest(normal(entry.path) + '\n' + id) }
  }

  orca.hooks.on('agent.launch.before', (event, next) => {
    if (!event.terminalId) return
    const started = Date.now()
    return serial(event.terminalId, async () => {
      const key = keyFor(event.terminalId)
      // Reused terminal: even a launch that cannot be tracked must retire
      // the previous binding, otherwise a later done could bill the wrong run.
      if ((await call('storage.get', { key })).value) await call('storage.delete', { key })
      const bind = await local(event.workspaceId)
      if (!bind) return
      const session = randomUUID()
      const result = await send(bind.binary, {
        hook_event_name: 'start', cwd: bind.cwd, session_id: session, turn_id: session
      })
      const env = result.env
      if (!env || !drive(env.TEMP) || env.TMP !== env.TEMP || !drive(env.TASKFOOT_WORK_DIR)
          || env.TASKFOOT_RUN_ID !== result.run_id || Date.now() - started > 1600) return
      await save(key, { session, turn: session, bound: bind.bound, last: started, done: false })
      if (Date.now() - started > 1800) {
        await call('storage.delete', { key })
        return
      }
      // Do not pass arbitrary fields from a child response into the host.
      return next({ ...event, env: { ...event.env, TEMP: env.TEMP, TMP: env.TMP,
        TASKFOOT_WORK_DIR: env.TASKFOOT_WORK_DIR, TASKFOOT_RUN_ID: result.run_id } })
    })
  })

  orca.events.on('agent.status.changed', event => {
    if (!event.terminalId || !Number.isFinite(event.receivedAt)) return
    return serial(event.terminalId, async () => {
      const key = keyFor(event.terminalId)
      const { value: saved } = await call('storage.get', { key })
      if (!saved || event.receivedAt < saved.last) return
      const state = event.mainAgent?.state ?? event.state
      if (!['working', 'done'].includes(state)) return
      const bind = await local(event.workspaceListId ?? event.workspaceId)
      if (!bind || bind.bound !== saved.bound) return
      if ((state === 'done') === saved.done) {
        if (event.receivedAt > saved.last) await save(key, { ...saved, last: event.receivedAt })
        return
      }
      const turn = state === 'working' ? randomUUID() : saved.turn
      const reply = await send(bind.binary, { hook_event_name: state === 'working' ? 'start' : 'done',
        cwd: bind.cwd, session_id: saved.session, turn_id: turn, outcome: event.mainAgent?.outcome })
      await save(key, { ...saved, turn, last: event.receivedAt, done: state === 'done' })
      if (reply.summary) orca.log(reply.summary)
    })
  })
}

export default function activate(orca) {
  register(orca, invoke)
}
