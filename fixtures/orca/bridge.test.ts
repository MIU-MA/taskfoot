// Copied next to an unchanged prepared worker by scripts/check-orca-host.mjs.
import { assert, mockHost, mountWorker, test } from 'orca/testing'
import * as main from './worker.mjs'

test('prepared worker registers an actual CLI run and settles it through Orca events', async () => {
  const cwd = process.env.TASKFOOT_FIXTURE_WORKSPACE
  assert.ok(cwd)
  const raw = 'repo-a::' + cwd.replaceAll('\\', '/')
  const identity = 'identity:wt2:local:fixture'
  const host = mockHost({ results: {
    'workspace.list': { workspaces: [{ id: identity, projectId: 'repo-a', hostId: 'local', path: cwd,
      name: 'Fixture', kind: 'worktree', branch: null }], truncated: false }
  } })
  const worker = await mountWorker(main, { host })
  const entry = { agent: 'codex', workspaceId: raw, workspaceKind: 'worktree' as const,
    terminalId: 'synthetic-1', command: 'FIXTURE_NOT_A_COMMAND', env: { SAMPLE: 'kept' } }
  const result = await worker.hooks.fire('agent.launch.before', entry)
  assert.equal(result.kind, 'continue')
  if (result.kind !== 'continue') throw new Error('unexpected launch result')
  const env = result.event.env
  assert.ok(env.TASKFOOT_RUN_ID && env.TASKFOOT_WORK_DIR && env.TEMP === env.TMP)
  assert.equal(env.SAMPLE, 'kept')
  assert.equal(result.event.command, entry.command)
  const begin = Date.now()
  for (const [i, state] of (['working', 'waiting', 'done', 'done'] as const).entries()) {
    await worker.emit('agent.status.changed', { terminalId: entry.terminalId, workspaceId: raw,
      workspaceListId: identity, paneKey: 'p', sessionId: 'FIXTURE_PRIVATE', state, receivedAt: begin + i,
      mainAgent: { state, stateStartedAt: begin + i, outcome: state === 'done' ? 'failure' : undefined } })
  }
  assert.deepEqual(worker.refusals, [])
  assert.equal(worker.logs.length, 1)
  assert.ok(worker.logs[0].includes(env.TASKFOOT_RUN_ID))
  assert.ok(!JSON.stringify([worker.logs, host.data()]).includes('FIXTURE_'))
  await worker.deactivate()
})
