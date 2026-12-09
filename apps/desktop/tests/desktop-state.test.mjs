import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { tsImport } from 'tsx/esm/api'

const options = {
  parentURL: import.meta.url,
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
}
const { sessionRows } = await tsImport('../src/lib/session-rows.ts', options)
const { elapsed } = await tsImport('../src/lib/task-progress.ts', options)
const { agentCliState, agentMcpState } = await tsImport(
  '../src/lib/cli-labels.ts',
  options,
)

const filters = { cli_id: null, cwd: null, query: null }
const task = {
  id: 'second',
  session_id: 'session',
  parent_task_id: 'first',
  state: 'running',
  cli_id: 'codex',
  prompt: 'Follow-up',
}
const session = { id: task.session_id, state: task.state }

test('a resumed task matches the initial prompt, never its follow-up', () => {
  const details = [{ session, tasks: [{ prompt_preview: 'Initial prompt' }] }]
  const search = (query, data = details) =>
    sessionRows([task], [], data, { ...filters, query }, null).activeRows
  assert.deepEqual(search('INITIAL'), [task])
  assert.deepEqual(search('Follow-up'), [])
  assert.deepEqual(search('Follow-up', []), [])
})

test('active tasks and notification targets do not duplicate history or bypass filters', () => {
  const past = { id: 'past', state: 'succeeded' }
  const navigation = { id: 'other', state: 'failed' }
  const rows = (target, search = filters) =>
    sessionRows([task], [session, past], [], search, target).historyRows
  assert.deepEqual(rows(past), [past])
  assert.deepEqual(rows(navigation), [navigation, past])
  assert.deepEqual(rows(navigation, { ...filters, query: 'initial' }), [past])
})

test('finished tasks without an end timestamp do not show a running clock', () => {
  const started = { ...task, started_at: '2026-01-01T00:00:00Z' }
  const now = Date.parse(started.started_at) + 5000
  assert.ok(elapsed(started, now).label)
  assert.equal(elapsed({ ...started, state: 'failed' }, now).label, null)
})

test('a newly enabled CLI is pending until the saved configuration is checked', () => {
  const config = { executable: 'hermes', enabled: false }
  const enabled = { ...config, enabled: true }
  const status = {
    config,
    resolved_path: '/bin/hermes',
    startup_verified: false,
  }
  assert.equal(agentCliState(enabled, status).tone, 'muted')
  assert.equal(
    agentCliState(enabled, { ...status, config: enabled }).tone,
    'danger',
  )
})

test('compact CLI labels never hide a path change or failed startup', () => {
  const config = { executable: 'codex', enabled: true }
  const status = { config, resolved_path: '/bin/codex', startup_verified: true }
  assert.ok(agentCliState(config, status).shortLabel)
  assert.equal(
    agentCliState({ ...config, executable: '/other' }, status).shortLabel,
    undefined,
  )
  assert.equal(
    agentCliState(config, { ...status, startup_verified: false }).shortLabel,
    undefined,
  )
})

test('an unchecked or broken MCP connection retains the full status', () => {
  const client = { state: 'installed', tracks_client: true, items: [] }
  assert.ok(agentMcpState(client).shortLabel)
  assert.equal(agentMcpState().shortLabel, undefined)
  assert.equal(
    agentMcpState({ ...client, diagnostics: { protocol: { passed: false } } })
      .shortLabel,
    undefined,
  )
  assert.equal(
    agentMcpState({ ...client, tracks_client: false }).shortLabel,
    undefined,
  )
})
