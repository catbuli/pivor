import assert from 'node:assert/strict'
import { test } from 'node:test'
import { latestRequest } from '../src/lib/latest-request.ts'

function deferred() {
  let resolve
  let reject
  const promise = new Promise((onResolve, onReject) => {
    resolve = onResolve
    reject = onReject
  })
  return { promise, resolve, reject }
}

test('overlapping refreshes share one request and the next refresh reloads', async () => {
  let calls = 0
  const loader = latestRequest(async () => ++calls)
  const first = loader.run()
  const second = loader.run()
  assert.equal(first.request, second.request)
  assert.equal(await first.request, 1)
  first.finish()
  assert.equal(second.current(), true)
  assert.equal(await second.request, 1)
  second.finish()
  assert.equal(await loader.run().request, 2)
  assert.equal(second.current(), false)
})

for (const outcome of ['resolve', 'reject']) {
  test(`a refresh that ${outcome}s after saving cannot replace the new state`, async () => {
    const beforeSave = deferred()
    const afterSave = deferred()
    const queue = [beforeSave, afterSave]
    const loader = latestRequest(() => queue.shift().promise)
    const old = loader.run()
    let state = 'saved'
    const stale = old.request.then(
      (value) => {
        if (old.current()) state = value
      },
      () => {
        if (old.current()) state = 'error'
      },
    )
    await Promise.resolve()
    loader.invalidate()
    const current = loader.run()
    beforeSave[outcome](outcome === 'resolve' ? 'old' : new Error('old'))
    await stale
    old.finish()
    assert.equal(state, 'saved')
    assert.equal(current.current(), true)
    afterSave.resolve('fresh')
    assert.equal(await current.request, 'fresh')
    current.finish()
  })
}

test('a failed refresh releases the pending request for retry', async () => {
  let calls = 0
  const loader = latestRequest(async () => {
    if (++calls === 1) throw new Error('offline')
    return 'online'
  })
  const failed = loader.run()
  await assert.rejects(failed.request, /offline/)
  failed.finish()
  assert.equal(await loader.run().request, 'online')
})
