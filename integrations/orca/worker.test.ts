import { assert, mockHost, mountWorker, test } from 'orca/testing'
import * as main from './worker.mjs'

test('unconfigured launches never change the agent environment', async () => {
  const worker = await mountWorker(main)
  const entry = {
    agent: 'codex', workspaceId: 'workspace', workspaceKind: 'folder' as const,
    terminalId: 'test', command: 'codex', env: { EXAMPLE: 'kept' }
  }
  assert.deepEqual(await worker.hooks.fire('agent.launch.before', entry), {
    kind: 'continue', event: entry
  })
  await worker.deactivate()
})

const workspace = 'D:\\fixture'
const settings = { binary: workspace + '\\taskfoot.exe', workspace }
const ws = { id: 'ws', hostId: 'local', path: workspace, name: 'Fixture', kind: 'folder', branch: null }
const launch = {
  agent: 'codex', workspaceId: 'ws', workspaceKind: 'folder' as const,
  terminalId: 'term', command: 'SYNTHETIC_PRIVATE', env: { EXAMPLE: 'kept' }
}

// Orca 1.4.309 supplies a raw worktree key to the launch hook and can use
// a different, opaque identity for workspace.list and status changes.
const tree = { ...ws, id: 'identity:wt2:local:synthetic', kind: 'worktree',
  projectId: 'repo-fixture', path: 'D:/fixture' }
const raw = 'repo-fixture::D:/fixture'
const startTree = { ...launch, workspaceId: raw, workspaceKind: 'worktree' as const }
const dirs = {
  TASKFOOT_RUN_ID: 'registered', TEMP: workspace + '\\tmp', TMP: workspace + '\\tmp',
  TASKFOOT_WORK_DIR: workspace + '\\work'
}

test('a local worktree pairs its launch key with its list identity, including a raw status fallback', async () => {
  const host = mockHost({ settings, results: {
    'workspace.list': { workspaces: [tree], truncated: false }
  } })
  const calls: any[] = []
  const worker = await mountWorker({ default(orca) {
    main.register(orca, async (_: string, input: any) => {
      calls.push(input)
      return { run_id: 'registered', env: dirs }
    })
  } }, { host })
  for (const [i, workspaceListId] of [tree.id, undefined].entries()) {
    const event = { ...startTree, terminalId: 'terminal-' + i }
    const result = await worker.hooks.fire('agent.launch.before', event)
    assert.deepEqual(result, { kind: 'continue', event: { ...event, env: { ...event.env, ...dirs } } })
    const status = { workspaceId: raw, paneKey: 'p', terminalId: event.terminalId,
      state: 'done' as const, receivedAt: Date.now() + 100 }
    await worker.emit('agent.status.changed', { ...status, workspaceListId: tree.id, workspaceId: 'other::D:/fixture' })
    assert.equal(calls.length, i * 2 + 1)
    await worker.emit('agent.status.changed', { ...status, workspaceListId })
    assert.equal(calls.length, i * 2 + 2)
    assert.equal(calls[i * 2].session_id, calls[i * 2 + 1].session_id)
    assert.equal(calls[i * 2].cwd, workspace)
  }
  assert.deepEqual(worker.refusals, [])
  await worker.deactivate()
})

test('never infer a raw worktree from a path alone, truncated data, duplicates or non-local hosts', async () => {
  const scenarios = [
    { rows: [{ ...tree, projectId: 'other' }] },
    { rows: [{ ...tree, path: 'D:/fixture-other' }] },
    { rows: [{ ...tree, hostId: 'ssh:other' }] },
    { rows: [{ ...tree, hostId: null }] },
    { rows: [{ ...tree, kind: 'folder' }] },
    { rows: [tree], truncated: true },
    { rows: [tree, { ...tree, id: 'identity:wt2:local:duplicate' }] },
    { rows: [tree, { ...tree, id: raw, hostId: 'runtime:other' }] },
    { rows: [tree], id: 'repo-fixture::D:/project/../fixture' },
    { rows: [tree], id: 'repo-fixture::D:/fixture2' }
  ]
  for (const { rows, truncated, id } of scenarios) {
    const host = mockHost({ settings, results: {
      'workspace.list': { workspaces: rows, truncated: truncated ?? false }
    } })
    let calls = 0
    const worker = await mountWorker({ default(orca) {
      main.register(orca, async () => { calls++; return { run_id: 'registered', env: dirs } })
    } }, { host })
    const event = { ...startTree, workspaceId: id ?? raw }
    const result = await worker.hooks.fire('agent.launch.before', event)
    assert.equal(calls, 0)
    assert.deepEqual(result, { kind: 'continue', event })
    await worker.deactivate()
  }
})

test('local launch passes through env, pairs turns, ignores stale and foreign completion', async () => {
  const calls: any[] = []
  const host = mockHost({ settings, results: {
    'workspace.list': { workspaces: [ws, { ...ws, id: 'remote', hostId: 'remote' }], truncated: false }
  } })
  const env = {
    TASKFOOT_RUN_ID: 'registered', TEMP: workspace + '\\tmp', TMP: workspace + '\\tmp',
    TASKFOOT_WORK_DIR: workspace + '\\work'
  }
  const worker = await mountWorker({ default(orca) {
    main.register(orca, async (exe: string, data: any) => {
      assert.equal(exe, settings.binary)
      calls.push(data)
      return { run_id: 'registered', env: { ...env, INJECT: 'unsafe' } }
    })
  } }, { host })
  const result = await worker.hooks.fire('agent.launch.before', launch)
  assert.deepEqual(result, { kind: 'continue', event: { ...launch, env: { ...launch.env, ...env } } })
  const now = Date.now()
  const emit = (state: 'working' | 'done', offset: number, workspaceId = 'ws') =>
    worker.emit('agent.status.changed', {
      terminalId: 'term', workspaceListId: workspaceId, workspaceId, paneKey: 'pane',
      state, receivedAt: now + offset,
      mainAgent: { state, stateStartedAt: now + offset, outcome: state === 'done' ? 'success' : undefined }
    })
  await emit('working', 2)
  await emit('done', 1)
  await emit('done', 3, 'remote')
  assert.equal(calls.length, 1)
  await emit('done', 5)
  await emit('done', 6)
  await emit('working', 7)
  await emit('done', 8)
  assert.deepEqual(calls.map(x => x.hook_event_name), ['start', 'done', 'start', 'done'])
  assert.equal(calls[0].turn_id, calls[1].turn_id)
  assert.equal(calls[0].session_id, calls[2].session_id)
  assert.ok(calls[0].turn_id !== calls[2].turn_id)
  assert.equal(calls[2].turn_id, calls[3].turn_id)
  assert.equal(calls[3].outcome, 'success')
  assert.ok(!JSON.stringify([calls, host.data()]).includes(launch.command))
  const remote = { ...launch, workspaceId: 'remote' }
  assert.deepEqual(await worker.hooks.fire('agent.launch.before', remote),
    { kind: 'continue', event: remote })
  await emit('working', 9)
  assert.equal(calls.length, 4)
  assert.deepEqual(worker.refusals, [])
  await worker.deactivate()
})

test('stale, blocked, duplicate and foreign session events cannot close a turn', async () => {
  const calls: any[] = []
  const host = mockHost({ settings, results: {
    'workspace.list': { workspaces: [ws], truncated: false }
  } })
  const env = {
    TASKFOOT_RUN_ID: 'registered', TEMP: workspace + '\\tmp', TMP: workspace + '\\tmp',
    TASKFOOT_WORK_DIR: workspace + '\\work'
  }
  const worker = await mountWorker({ default(orca) {
    main.register(orca, async (_exe: string, event: any) => {
      calls.push(event)
      return { run_id: 'registered', env }
    })
  } }, { host })
  const original = { ...launch, env: { Temp: 'old', TmP: 'old', PRESERVE: 'value' } }
  const result = await worker.hooks.fire('agent.launch.before', original)
  assert.deepEqual(result, { kind: 'continue', event: { ...original, env: { PRESERVE: 'value', ...env } } })
  const now = Date.now() + 100
  const rawSession = 'PRIVATE_SESSION_TAG'
  const emit = (state: 'working'|'blocked'|'waiting'|'done', receipt: number,
    changed: number, sessionId = rawSession) => worker.emit('agent.status.changed', {
    workspaceId: 'ws', workspaceListId: 'ws', paneKey: 'p', terminalId: 'term',
    sessionId, state, receivedAt: now + receipt, mainAgent: {
      state, stateStartedAt: now + changed, outcome: state === 'done' ? 'cancellation' : undefined
    }
  })
  await emit('working', 1, 1)
  await emit('blocked', 2, 2)
  await emit('waiting', 3, 3)
  await emit('done', 4, 4, 'not-the-same-session')
  await emit('done', 5, 0)
  assert.equal(calls.length, 1)
  await emit('done', 6, 6)
  await emit('done', 7, 6)
  await emit('working', 8, 2)
  assert.equal(calls.length, 2)
  assert.equal(calls[1].outcome, 'cancellation')
  assert.ok(!JSON.stringify([calls, host.data()]).includes(rawSession))
  assert.deepEqual(worker.refusals, [])
  await worker.deactivate()
})

test('missing terminal, inherited binding and bridge failure all leave the event unchanged', async () => {
  const host = mockHost({ settings, results: { 'workspace.list': { workspaces: [ws], truncated: false } } })
  let attempts = 0
  const worker = await mountWorker({ default(orca) {
    main.register(orca, async () => {
      attempts++
      throw new Error('synthetic failure')
    })
  } }, { host })
  const inherited = { ...launch, env: { taskfoot_run_id: 'existing' } }
  const noId = { ...launch, terminalId: undefined }
  for (const event of [noId, inherited, launch]) {
    assert.deepEqual(await worker.hooks.fire('agent.launch.before', event), { kind: 'continue', event })
  }
  assert.equal(attempts, 1)
  assert.deepEqual(worker.refusals, [])
  await worker.deactivate()
})

test('storage guard keeps the terminal unchanged on a low-space warning or an unrelated cache', async () => {
  const event = { ...launch, env: { EXAMPLE: 'kept', Temp: 'old', Cargo_Target_Dir: 'inherited' } }
  const tmp = 'D:\\scratch\\TaskFoot-fixture\\turn\\tmp'
  const run = { ...dirs, TEMP: tmp, TMP: tmp, TASKFOOT_WORK_DIR: 'D:\\scratch\\TaskFoot-fixture\\turn\\work' }
  const cache = 'D:\\scratch\\TaskFoot-fixture\\cargo'
  for (const [result, useCache] of [
    [{ guard_warning: 'low_space' }, false],
    [{ guard_warning: 'storage_unavailable' }, false],
    [{ run_id: 'registered', env: { ...run, CARGO_TARGET_DIR: 'D:\\elsewhere\\cargo' } }, false],
    [{ run_id: 'registered', env: { ...run, CARGO_TARGET_DIR: cache, INJECT: 'no' } }, true]
  ] as const) {
    const host = mockHost({ settings, results: { 'workspace.list': { workspaces: [ws], truncated: false } } })
    const worker = await mountWorker({ default(orca) {
      main.register(orca, async () => result)
    } }, { host })
    const response = await worker.hooks.fire('agent.launch.before', event)
    const changed = { ...event, env: { ...run, EXAMPLE: 'kept', CARGO_TARGET_DIR: cache } }
    assert.deepEqual(response, { kind: 'continue', event: useCache ? changed : event })
    assert.deepEqual(worker.refusals, [])
    await worker.deactivate()
  }
})
