import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
  compareUpdateVersions,
  createClientUpdateStore,
  hasUpdateNotice,
} from '../src/lib/client-update-store.ts'

const skippedKey = 'pivor.skippedUpdateVersion'
const pendingKey = 'pivor.pendingUpdatedVersion'

function deferred() {
  let resolve
  let reject
  const promise = new Promise((yes, no) => {
    resolve = yes
    reject = no
  })
  return { promise, resolve, reject }
}

function fixture(overrides = {}, initial = {}) {
  const values = new Map(Object.entries(initial))
  const storage = {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
    removeItem: (key) => values.delete(key),
  }
  const result = {
    current_version: '0.1.0',
    configured: true,
    latest_version: '0.1.1',
    update_available: true,
    updater_available: true,
    notes: '## Improvements\n\n- Faster updates',
    published_at: '2026-12-09T08:00:00Z',
    tag: 'v0.1.1',
    release_url: null,
    download_url: null,
    sha256: null,
    detail: '',
  }
  const calls = []
  const dependencies = {
    storage: () => storage,
    checkForUpdates: async () => result,
    downloadUpdate: async (request, onProgress) => {
      calls.push(['download', request])
      onProgress({
        stage: 'downloading',
        downloaded_bytes: 50,
        total_bytes: 100,
      })
      onProgress({ stage: 'ready', downloaded_bytes: 100, total_bytes: 100 })
    },
    installUpdate: async (request) => {
      calls.push(['install', request])
      assert.equal(values.get(pendingKey), request.version)
    },
    ...overrides,
  }
  return {
    store: createClientUpdateStore(dependencies),
    result,
    values,
    calls,
    dependencies,
  }
}

test('startup shows one dialog per session and later keeps the entry without reopening', async () => {
  const { store } = fixture()
  await store.check(true)
  assert.equal(store.getSnapshot().dialogOpen, true)
  store.closeDialog()
  await store.check(true)
  assert.equal(store.getSnapshot().dialogOpen, false)
  assert.equal(hasUpdateNotice(store.getSnapshot()), true)
  assert.deepEqual(store.takeNotices(), [])
  store.openDialog()
  assert.equal(store.getSnapshot().dialogOpen, true)
})

test('skip persists and hides automatic prompts and badges, manual check still opens it', async () => {
  const { store, values, dependencies } = fixture()
  await store.check(true)
  store.skip()
  assert.equal(values.get(skippedKey), '0.1.1')
  assert.equal(hasUpdateNotice(store.getSnapshot()), false)
  const restarted = createClientUpdateStore(dependencies)
  await restarted.check(true)
  assert.equal(restarted.getSnapshot().dialogOpen, false)
  assert.equal(hasUpdateNotice(restarted.getSnapshot()), false)
  await restarted.check()
  assert.equal(restarted.getSnapshot().dialogOpen, true)
  assert.equal(values.get(skippedKey), '0.1.1')
  await restarted.download()
  assert.equal(values.has(skippedKey), false)
  assert.equal(hasUpdateNotice(restarted.getSnapshot()), true)
})

test('a higher release clears skip and automatically opens, an older release retains it', async () => {
  const { store, result, values } = fixture({}, { [skippedKey]: '0.1.0' })
  await store.check(true)
  assert.equal(values.has(skippedKey), false)
  assert.equal(store.getSnapshot().dialogOpen, true)
  result.latest_version = '0.1.2'
  store.skip()
  result.latest_version = '0.1.1'
  await store.check(true)
  assert.equal(values.get(skippedKey), '0.1.2')
})

for (const message of ['HTTP 404', 'Network unavailable']) {
  test(`manual failure creates one error notice; startup failure stays silent: ${message}`, async () => {
    const error = new Error(message)
    const { store } = fixture({
      checkForUpdates: async () => {
        throw error
      },
    })
    await store.check(true)
    assert.deepEqual(store.takeNotices(), [])
    await store.check()
    assert.deepEqual(store.takeNotices(), [{ kind: 'error', error }])
    assert.deepEqual(store.takeNotices(), [])
    assert.equal(store.getSnapshot().checking, false)
  })
}

test('manual check joining startup shares the request and upgrades its feedback', async () => {
  const response = deferred()
  let calls = 0
  const { store, result } = fixture({
    checkForUpdates: () => {
      calls++
      return response.promise
    },
  })
  const startup = store.check(true)
  const manual = store.check()
  assert.equal(startup, manual)
  response.resolve({ ...result, update_available: false })
  await manual
  assert.equal(calls, 1)
  assert.deepEqual(store.takeNotices(), [{ kind: 'current', version: '0.1.0' }])
})

test('a current-version response closes a stale update dialog and only manual checks announce it', async () => {
  const { store, result } = fixture()
  await store.check()
  assert.equal(store.getSnapshot().dialogOpen, true)
  result.update_available = false
  await store.check(true)
  assert.equal(store.getSnapshot().dialogOpen, false)
  assert.equal(hasUpdateNotice(store.getSnapshot()), false)
  assert.deepEqual(store.takeNotices(), [])
  await store.check()
  assert.deepEqual(store.takeNotices(), [{ kind: 'current', version: '0.1.0' }])
})

test('joining failed startup gives manual callers the error and retry is allowed', async () => {
  const response = deferred()
  const { store, dependencies } = fixture({
    checkForUpdates: () => response.promise,
  })
  const first = store.check(true)
  store.check()
  const error = new Error('offline')
  response.reject(error)
  await first
  assert.deepEqual(store.takeNotices(), [{ kind: 'error', error }])
  dependencies.checkForUpdates = async () => ({
    configured: false,
    update_available: false,
  })
  await store.check()
  assert.deepEqual(store.takeNotices(), [{ kind: 'unconfigured' }])
})

test('download and verified readiness never install; closing and checking preserves ready cache', async () => {
  const transfer = deferred()
  let onProgress
  const { store, calls } = fixture({
    downloadUpdate: (_, progress) => {
      onProgress = progress
      return transfer.promise
    },
  })
  await store.check()
  const download = store.download()
  assert.equal(store.getSnapshot().checking, false)
  assert.equal(store.getSnapshot().downloading, true)
  onProgress({ stage: 'downloading', downloaded_bytes: 20, total_bytes: 100 })
  assert.equal(store.getSnapshot().progress.downloaded_bytes, 20)
  assert.equal(store.getSnapshot().readyVersion, null)
  store.closeDialog()
  onProgress({ stage: 'verifying', downloaded_bytes: 100, total_bytes: 100 })
  assert.equal(store.getSnapshot().readyVersion, null)
  transfer.resolve()
  await download
  assert.equal(store.getSnapshot().dialogOpen, false)
  assert.equal(store.getSnapshot().readyVersion, '0.1.1')
  assert.deepEqual(calls, [])
  store.skip()
  assert.equal(hasUpdateNotice(store.getSnapshot()), true)
  await store.check()
  assert.equal(store.getSnapshot().dialogOpen, true)
  assert.equal(store.getSnapshot().readyVersion, '0.1.1')
})

test('failed verification stays downloadable with a Toast error and no readiness or restart marker', async () => {
  const error = new Error('Signature mismatch')
  const { store, calls, values } = fixture({
    downloadUpdate: async () => {
      throw error
    },
  })
  await store.check()
  await store.download()
  assert.equal(store.getSnapshot().readyVersion, null)
  assert.equal(store.getSnapshot().progress, null)
  assert.equal(store.getSnapshot().downloading, false)
  assert.deepEqual(store.takeNotices(), [{ kind: 'error', error }])
  await store.install()
  assert.deepEqual(calls, [])
  assert.equal(values.has(pendingKey), false)
})

test('active tasks require separate confirmation, cancel preserves ready cache, confirm writes marker', async () => {
  const installRequests = []
  let values
  const fixtureResult = fixture({
    installUpdate: async (request) => {
      assert.equal(values.get(pendingKey), '0.1.1')
      installRequests.push(request)
      if (!request.cancel_active_tasks) throw { code: 'active_tasks_running' }
    },
  })
  values = fixtureResult.values
  const { store, calls } = fixtureResult
  await store.check()
  await store.download()
  store.closeDialog()
  store.openDialog()
  await store.install()
  assert.equal(store.getSnapshot().confirmTasks, true)
  assert.equal(store.getSnapshot().installing, false)
  assert.equal(values.has(pendingKey), false)
  assert.deepEqual(store.takeNotices(), [])
  store.dismissConfirmation()
  assert.equal(store.getSnapshot().confirmTasks, false)
  assert.equal(store.getSnapshot().readyVersion, '0.1.1')
  await store.install()
  await store.install(true)
  assert.equal(store.getSnapshot().installing, true)
  assert.equal(store.getSnapshot().progress.stage, 'restarting')
  assert.equal(installRequests.length, 3)
  assert.deepEqual(
    calls.map(([action]) => action),
    ['download'],
  )
  assert.equal(values.get(pendingKey), '0.1.1')
})

test('failed install clears marker, retains downloaded cache and allows retry', async () => {
  const error = new Error('Installation failed')
  const { store, values, calls, dependencies } = fixture({
    installUpdate: async () => {
      throw error
    },
  })
  await store.check()
  await store.download()
  await store.install()
  assert.equal(values.has(pendingKey), false)
  assert.equal(store.getSnapshot().readyVersion, '0.1.1')
  assert.equal(store.getSnapshot().installing, false)
  assert.deepEqual(store.takeNotices(), [{ kind: 'error', error }])
  dependencies.installUpdate = async () => {}
  await store.install()
  assert.equal(values.get(pendingKey), '0.1.1')
  assert.equal(calls.length, 1)
})

test('busy download and restart reject duplicate operations and do not run extra checks', async () => {
  const transfer = deferred()
  let downloads = 0
  const { store, calls } = fixture({
    downloadUpdate: () => {
      downloads++
      return transfer.promise
    },
  })
  await store.check()
  const first = store.download()
  await store.download()
  await store.install()
  await store.check()
  store.skip()
  assert.equal(downloads, 1)
  assert.equal(store.getSnapshot().checking, false)
  transfer.resolve()
  await first
  await store.install()
  await store.install()
  store.closeDialog()
  assert.equal(store.getSnapshot().dialogOpen, true)
  assert.equal(calls.length, 1)
})

test('restart success consumes marker once only after target version is reached', () => {
  const { store, values, dependencies } = fixture({}, { [pendingKey]: '0.1.1' })
  store.completeUpdate('0.1.0')
  assert.deepEqual(store.takeNotices(), [])
  assert.equal(values.get(pendingKey), '0.1.1')
  store.completeUpdate('0.1.1')
  assert.deepEqual(store.takeNotices(), [{ kind: 'updated', version: '0.1.1' }])
  store.completeUpdate('0.1.1')
  assert.deepEqual(store.takeNotices(), [])
  const restarted = createClientUpdateStore(dependencies)
  restarted.completeUpdate('0.1.2')
  assert.deepEqual(restarted.takeNotices(), [])
})

test('a newer installed version confirms completion while corrupt markers are discarded silently', () => {
  const { store, values } = fixture({}, { [pendingKey]: '0.1.1' })
  store.completeUpdate('0.2.0')
  assert.deepEqual(store.takeNotices(), [{ kind: 'updated', version: '0.2.0' }])
  values.set(pendingKey, '{broken')
  store.completeUpdate('0.2.0')
  assert.equal(values.has(pendingKey), false)
  assert.deepEqual(store.takeNotices(), [])
})

test('storage unavailable does not break download, skip or completion', async () => {
  const { store } = fixture({
    storage: () => {
      throw new Error('disabled')
    },
  })
  store.setAutoCheck(false)
  await store.check()
  store.skip()
  assert.equal(hasUpdateNotice(store.getSnapshot()), false)
  await store.check()
  await store.download()
  assert.equal(store.getSnapshot().readyVersion, '0.1.1')
  store.completeUpdate('0.1.1')
  assert.deepEqual(store.takeNotices(), [])
})

test('version precedence handles patches, multi-digit components, prereleases and build metadata', () => {
  for (const [left, right, expected] of [
    ['0.1.10', '0.1.9', 1],
    ['1.0.0', '0.99.99', 1],
    ['0.1.1-beta.10', '0.1.1-beta.2', 1],
    ['0.1.1-beta', '0.1.1', -1],
    ['0.1.1', '0.1.1-beta', 1],
    ['0.1.1-beta', '0.1.1-beta.1', -1],
    ['0.1.1-1', '0.1.1-alpha', -1],
    ['v0.1.1+build', '0.1.1+other', 0],
    ['garbage', '0.1.1', null],
    ['0.1.1-beta.01', '0.1.1', null],
    ['01.1.1', '0.1.1', null],
  ])
    assert.equal(
      compareUpdateVersions(left, right),
      expected,
      `${left} vs ${right}`,
    )
})
