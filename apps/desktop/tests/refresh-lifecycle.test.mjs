import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { register } from 'tsx/esm/api'

const loader = register({
  namespace: 'refresh-lifecycle',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
})
const load = (path) => loader.import(path, import.meta.url)
const { observeTaskRefresh, startTaskQueryRefresh, startTaskUpdates } =
  await load('../src/lib/task-updates.ts')
const { observeClock } = await load('../src/lib/clock.ts')
const { nextRelativeTaskTime } = await load('../src/lib/task-labels.ts')
const { observeDesktopNavigation } = await load(
  '../src/lib/desktop-navigation.ts',
)
const { navigationAction } = await load('../src/navigation.ts')
await loader.unregister()

function desktop(context) {
  context.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 0 })
  const document = Object.assign(new EventTarget(), {
    visibilityState: 'visible',
    querySelector: () => null,
  })
  const add = context.mock.method(document, 'addEventListener')
  const remove = context.mock.method(document, 'removeEventListener')
  const sources = []
  const previous = {
    document: globalThis.document,
    EventSource: globalThis.EventSource,
  }
  globalThis.document = document
  globalThis.EventSource = class extends EventTarget {
    closed = false
    constructor() {
      super()
      sources.push(this)
    }
    close() {
      this.closed = true
    }
  }
  return {
    add,
    remove,
    sources,
    document,
    tick: (milliseconds) => context.mock.timers.tick(milliseconds),
    visibility: (state) => {
      document.visibilityState = state
      document.dispatchEvent(new Event('visibilitychange'))
    },
    send: (event) => sources.at(-1).onmessage({ data: JSON.stringify(event) }),
    connect: () => sources.at(-1).onopen(),
    restore: () => Object.assign(globalThis, previous),
  }
}

const output = {
  task_id: 'selected',
  session_id: 'current',
  sequence: 0,
  state: 'running',
}

test('output, state changes and connection changes refresh the relevant queries', (context) => {
  const ui = desktop(context)
  const notice = context.mock.fn()
  const close = startTaskUpdates(notice)
  const counts = { active: 0, history: 0, session: 0, detail: 0, settings: 0 }
  const refresh = (key, mode) => observeTaskRefresh(() => counts[key]++, mode)
  const stops = [
    refresh('active', 'active'),
    refresh('history', 'state'),
    refresh('session', { sessionId: 'current' }),
    refresh('detail', { taskId: 'selected' }),
    refresh('settings', 'poll'),
  ]
  context.after(() => {
    stops.forEach((stop) => stop())
    close()
    ui.restore()
  })

  ui.send({ ...output, task_id: 'other' })
  ui.tick(200)
  assert.deepEqual(counts, {
    active: 0,
    history: 0,
    session: 0,
    detail: 0,
    settings: 0,
  })
  ui.send(output)
  ui.send({ ...output, sequence: 1 })
  ui.tick(200)
  assert.deepEqual(counts, {
    active: 0,
    history: 0,
    session: 0,
    detail: 1,
    settings: 0,
  })
  ui.tick(1600)
  assert.equal(counts.active, 1)

  ui.send(output)
  ui.tick(50)
  ui.send({ ...output, sequence: null, state: 'waiting_input' })
  ui.tick(200)
  assert.deepEqual(counts, {
    active: 2,
    history: 1,
    session: 1,
    detail: 2,
    settings: 0,
  })
  ui.send({ ...output, sequence: null, state: 'succeeded' })
  ui.tick(200)
  assert.deepEqual(counts, {
    active: 3,
    history: 2,
    session: 2,
    detail: 3,
    settings: 0,
  })

  ui.connect()
  ui.tick(200)
  assert.equal(counts.settings, 1)
  ui.tick(19_999)
  assert.equal(counts.settings, 1)
  ui.tick(1)
  assert.equal(counts.settings, 2)
  ui.sources[0].onerror()
  ui.tick(200)
  assert.equal(counts.settings, 3)
  ui.tick(3999)
  assert.equal(counts.settings, 3)
  ui.tick(1)
  assert.equal(counts.settings, 4)

  ui.visibility('hidden')
  ui.send({ ...output, notice: { kind: 'inactivity' } })
  assert.equal(notice.mock.callCount(), 1)
  assert.equal(ui.sources.at(-1).closed, false)
})

test('hiding clears delayed and queued task refreshes while manual reads can finish', async (context) => {
  const ui = desktop(context)
  const close = startTaskUpdates(() => {})
  const requests = []
  const results = []
  const errors = []
  const idle = context.mock.fn()
  const query = startTaskQueryRefresh(
    () => {
      const request = Promise.withResolvers()
      requests.push(request)
      return request.promise
    },
    { taskId: 'selected' },
    {
      onResult: (value) => results.push(value),
      onError: (error) => errors.push(error),
      onIdle: idle,
    },
  )
  context.after(() => {
    query.stop()
    close()
    ui.restore()
  })

  await Promise.resolve()
  ui.document.dispatchEvent(new Event('blur'))
  ui.send(output)
  ui.tick(200)
  ui.send(output)
  ui.visibility('hidden')
  ui.tick(8000)
  ui.send(output)
  requests[0].resolve('initial')
  await Promise.resolve()
  assert.equal(requests.length, 1)

  query.refresh()
  query.refresh()
  assert.equal(requests.length, 2)
  requests[1].resolve('first manual')
  await Promise.resolve()
  assert.equal(requests.length, 3)
  requests[2].resolve('second manual')
  await Promise.resolve()

  ui.visibility('visible')
  ui.visibility('visible')
  ui.connect()
  ui.send(output)
  ui.tick(199)
  assert.equal(requests.length, 3)
  ui.tick(1)
  assert.equal(requests.length, 4)
  ui.send(output)
  query.stop()
  requests[3].reject(new Error('stale query'))
  await Promise.resolve()
  ui.tick(3000)
  assert.deepEqual(results, ['initial', 'first manual', 'second manual'])
  assert.deepEqual(errors, [])
  assert.equal(idle.mock.callCount(), 2)
  assert.equal(requests.length, 4)
  assert.equal(ui.add.mock.callCount(), 1)
  assert.equal(ui.remove.mock.callCount(), 1)
})

test('an effect replay releases the old task query before its initial load', async (context) => {
  const ui = desktop(context)
  const load = context.mock.fn(async () => 'current')
  const onResult = context.mock.fn()
  const callbacks = { onResult, onError: assert.fail, onIdle: () => {} }
  const old = startTaskQueryRefresh(load, 'poll', callbacks)
  old.stop()
  const current = startTaskQueryRefresh(load, 'poll', callbacks)
  context.after(() => {
    current.stop()
    ui.restore()
  })
  await Promise.resolve()
  await Promise.resolve()
  assert.equal(load.mock.callCount(), 1)
  assert.equal(onResult.mock.callCount(), 1)
  assert.equal(ui.add.mock.callCount(), 2)
  assert.equal(ui.remove.mock.callCount(), 1)
})

test('startup polling and the shared clock stop while hidden and clean up together', (context) => {
  const ui = desktop(context)
  const refresh = context.mock.fn()
  const live = context.mock.fn()
  const history = context.mock.fn()
  const stopRefresh = observeTaskRefresh(refresh, 'poll', undefined, true)
  const stopLive = observeClock(live, (now) => now + 1000)
  const stopHistory = observeClock(history, (now) =>
    nextRelativeTaskTime('1970-01-01T00:00:00Z', now),
  )
  context.after(ui.restore)
  assert.equal(ui.add.mock.callCount(), 1)
  ui.document.dispatchEvent(new Event('blur'))
  ui.tick(1000)
  assert.equal(refresh.mock.callCount(), 1)
  assert.equal(live.mock.callCount(), 2)
  assert.equal(history.mock.callCount(), 1)

  ui.visibility('hidden')
  ui.tick(59_000)
  assert.equal(refresh.mock.callCount(), 1)
  assert.equal(live.mock.callCount(), 2)
  assert.equal(history.mock.callCount(), 1)
  ui.visibility('visible')
  ui.visibility('visible')
  ui.tick(200)
  assert.equal(refresh.mock.callCount(), 2)
  assert.equal(live.mock.callCount(), 3)
  assert.equal(history.mock.callCount(), 2)

  stopRefresh()
  stopLive()
  stopHistory()
  assert.equal(ui.remove.mock.callCount(), 1)
  ui.tick(60_000)
  assert.equal(refresh.mock.callCount(), 2)
  assert.equal(live.mock.callCount(), 3)
  assert.equal(history.mock.callCount(), 2)
})

test('leaving an edited page prompts only when the destination changes', () => {
  const tasks = { page: 'settings', tab: 'tasks' }
  const codex = { page: 'cli', cliId: 'codex' }
  const dashboard = { page: 'dashboard' }
  const edited = (route) => ({ route, dirty: true, blocked: false })
  for (const route of [tasks, codex, dashboard, { page: 'agents' }]) {
    const next = { page: 'activity' }
    assert.equal(navigationAction(edited(route), { ...route }), 'enter')
    assert.equal(navigationAction(edited(route), next), 'confirm')
    assert.equal(
      navigationAction({ ...edited(route), dirty: false }, next),
      'enter',
    )
  }
  assert.equal(
    navigationAction(edited(tasks), { page: 'settings', tab: 'about' }),
    'confirm',
  )
  assert.equal(
    navigationAction(edited(codex), { page: 'cli', cliId: 'claude' }),
    'confirm',
  )
  assert.equal(navigationAction(edited(dashboard), codex), 'confirm')
})

test('navigation cannot replace a pending confirmation or interrupt a save', () => {
  const route = { page: 'agents' }
  for (const dirty of [true, false]) {
    const current = { route, dirty, blocked: true }
    assert.equal(navigationAction(current, { page: 'dashboard' }), 'stay')
  }
})

test('late navigation listeners dispose once and stale handlers cannot take navigation', async (context) => {
  const listener = Promise.withResolvers()
  let event
  const disposed = context.mock.fn(async () => {
    throw new Error('already gone')
  })
  const take = context.mock.fn(async () => null)
  const report = context.mock.fn()
  const navigation = observeDesktopNavigation(
    (handler) => {
      event = handler
      return listener.promise
    },
    take,
    async () => {},
    report,
  )
  navigation.stop()
  listener.resolve(disposed)
  await Promise.resolve()
  event()
  navigation.stop()
  await Promise.resolve()
  assert.equal(disposed.mock.callCount(), 1)
  assert.equal(take.mock.callCount(), 0)
  assert.equal(report.mock.callCount(), 0)
})

test('new navigation supersedes an old read and empty events preserve the current read', async (context) => {
  let event
  const details = Promise.withResolvers()
  const current = Promise.withResolvers()
  const requests = ['old', null, 'new']
  const applied = []
  const report = context.mock.fn()
  const disposed = context.mock.fn()
  const listener = observeDesktopNavigation(
    async (handler) => {
      event = handler
      return disposed
    },
    async () => requests.shift() ?? null,
    async (id, isCurrent) => {
      await (id === 'old' ? details.promise : current.promise)
      if (isCurrent()) applied.push(id)
    },
    report,
  )
  await Promise.resolve()
  await Promise.resolve()
  event()
  event()
  await Promise.resolve()
  await Promise.resolve()
  details.reject(new Error('old detail failed'))
  event()
  await Promise.resolve()
  current.resolve()
  await Promise.resolve()
  assert.deepEqual(applied, ['new'])
  assert.equal(report.mock.callCount(), 0)
  listener.stop()
  listener.stop()
  assert.equal(disposed.mock.callCount(), 1)
})

test('manual navigation invalidates an outstanding native detail lookup', async (context) => {
  const lookup = Promise.withResolvers()
  const apply = context.mock.fn()
  const report = context.mock.fn()
  const listener = observeDesktopNavigation(
    async () => () => {},
    async () => 'cli',
    async (id, isCurrent) => {
      await lookup.promise
      if (isCurrent()) apply(id)
    },
    report,
  )
  await Promise.resolve()
  await Promise.resolve()
  listener.invalidate()
  lookup.resolve()
  await Promise.resolve()
  assert.equal(apply.mock.callCount(), 0)
  assert.equal(report.mock.callCount(), 0)
  listener.stop()
})

test('navigation listener failures report once and still attempt the pending navigation', async (context) => {
  const failure = new Error('listener failed')
  const take = context.mock.fn(async () => 'initial')
  const apply = context.mock.fn(async () => {})
  const report = context.mock.fn()
  const listener = observeDesktopNavigation(
    async () => {
      throw failure
    },
    take,
    apply,
    report,
  )
  await Promise.resolve()
  await Promise.resolve()
  assert.equal(take.mock.callCount(), 1)
  assert.equal(apply.mock.calls[0].arguments[0], 'initial')
  assert.deepEqual(
    report.mock.calls.map((call) => call.arguments[0]),
    [failure],
  )
  listener.stop()
})
