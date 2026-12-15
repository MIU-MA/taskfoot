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
