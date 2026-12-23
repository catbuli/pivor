import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { Readable, Writable } from 'node:stream'
import { finished } from 'node:stream/promises'
import { test } from 'node:test'
import { promisify } from 'node:util'
import { loadConfigFromFile } from 'vite'

class PreviewResponse extends Writable {
  statusCode = 200
  headers = {}
  chunks = []

  setHeader(name, value) {
    this.headers[name.toLowerCase()] = value
  }

  writeHead(status, headers = {}) {
    this.statusCode = status
    this.headersSent = true
    for (const [name, value] of Object.entries(headers))
      this.setHeader(name, value)
    return this
  }

  flushHeaders() {}

  _write(chunk, _encoding, callback) {
    this.chunks.push(chunk)
    callback()
  }
}

test('Vite preview authenticates API and SSE before contacting the service', async (t) => {
  const dataDir = await mkdtemp(join(tmpdir(), 'pivor-preview-test-'))
  const previousDataDir = process.env.PIVOR_DATA_DIR
  t.after(async () => {
    if (previousDataDir === undefined) delete process.env.PIVOR_DATA_DIR
    else process.env.PIVOR_DATA_DIR = previousDataDir
    await rm(dataDir, { recursive: true, force: true })
  })
  const backendToken = 'fixture-backend-token'
  const endpoint = 'http://127.0.0.1:34567'
  const antigravity = {
    id: 'antigravity',
    interactive_approval: false,
    auto_review: true,
    antigravity_sandbox: {
      allowed_domains: ['example.com'],
      writable_roots: ['/fixture/writable'],
    },
  }
  const deepseek = {
    id: 'deepseek',
    interactive_approval: false,
    auto_review: true,
    deepseek_sandbox: { writable_roots: ['/fixture/shared'] },
  }
  const zcode = { id: 'zcode', interactive_approval: true, auto_review: false }
  const settings = { clis: [antigravity, deepseek, zcode] }
  const cliStatuses = settings.clis.map((config) => ({
    config,
    capabilities: { interactive_approval: true, auto_review: config.id !== 'zcode' },
  }))
  const task = {
    id: 'deepseek-1',
    cli_id: 'deepseek',
    permission_context: { deepseek_sandbox: { writable_root_count: 1 } },
  }
  process.env.PIVOR_DATA_DIR = dataDir
  const upstream = t.mock.method(globalThis, 'fetch', async (_url, options) => {
    if (options.headers.Accept === 'text/event-stream') {
      return new Response('data: {"ok":true}\n\n', {
        headers: { 'Content-Type': 'text/event-stream' },
      })
    }
    if (_url.endsWith('/health'))
      return Response.json({ mcp_command: '/fixture/standalone/pivor' })
    if (_url.endsWith('/clis')) return Response.json(cliStatuses)
    if (_url.endsWith('/settings') && options.method === 'GET')
      return Response.json(settings)
    if (_url.endsWith(`/tasks/${task.id}`)) return Response.json(task)
    return Response.json({ ok: true })
  })
  const root = resolve(import.meta.dirname, '..')
  const { stdout } = await promisify(execFile)(
    'cargo',
    ['run', '--quiet', '--locked', '-p', 'pivor-cli', '--', 'paths'],
    { cwd: resolve(root, '../..') },
  )
  const paths = JSON.parse(stdout)
  const writeDiscovery = (version) =>
    writeFile(
      join(dataDir, 'runtime.json'),
      JSON.stringify({ endpoint, token: backendToken, api_version: version }),
    )
  await writeDiscovery(paths.api_version)
  const { config } = await loadConfigFromFile(
    { command: 'serve', mode: 'development' },
    join(root, 'vite.dev.config.ts'),
  )
  const plugin = config.plugins
    .flat()
    .find((plugin) => plugin?.name === 'pivor-local-preview')
  const port = 1421
  const host = `127.0.0.1:${port}`
  const origin = `http://${host}`
  let middleware
  function startPreview() {
    plugin.configureServer({
      config: { root },
      httpServer: { address: () => ({ address: '127.0.0.1', port }) },
      middlewares: {
        use: (handler) => {
          middleware = handler
        },
      },
      transformIndexHtml: async (_path, html) => html,
    })
  }
  startPreview()

  async function send(path, { method = 'GET', headers, body } = {}) {
    const request = Object.assign(
      Readable.from(body === undefined ? [] : [body]),
      {
        url: path,
        method,
        headers: { host, ...headers },
      },
    )
    const response = new PreviewResponse()
    await middleware(request, response, (error) => {
      if (error) throw error
      response.writeHead(404).end()
    })
    await finished(response)
    return {
      status: response.statusCode,
      headers: response.headers,
      body: Buffer.concat(response.chunks).toString('utf8'),
    }
  }

  const navigation = {
    'sec-fetch-mode': 'navigate',
    'sec-fetch-dest': 'document',
    'sec-fetch-site': 'none',
  }
  const pageToken = (body) =>
    body.match(/name="pivor-preview-token" content="([a-f0-9]{64})"/)?.[1]
  let token
  await t.test(
    'only the allowed page navigation receives a preview credential',
    async () => {
      const page = await send('/', { headers: navigation })
      assert.equal(page.status, 200)
      assert.equal(page.headers['cache-control'], 'no-store')
      token = pageToken(page.body)
      assert.ok(token)
      assert.ok(!page.body.includes(backendToken))
      for (const headers of [
        {},
        { ...navigation, 'sec-fetch-site': 'cross-site' },
        { ...navigation, 'sec-fetch-dest': 'iframe' },
        { ...navigation, host: `localhost:${port}` },
        { ...navigation, origin: 'http://other.example' },
      ]) {
        const response = await send('/', { headers })
        assert.equal(pageToken(response.body), undefined)
      }
    },
  )

  await t.test(
    'the preview rejects an incompatible service before forwarding',
    async () => {
      await writeDiscovery(paths.api_version - 1)
      const before = upstream.mock.callCount()
      const result = await send('/__pivor/snapshot', {
        headers: { 'x-pivor-preview-token': token },
      })
      assert.equal(result.status, 503)
      assert.equal(JSON.parse(result.body).code, 'incompatible_service')
      assert.equal(upstream.mock.callCount(), before)
      await writeDiscovery(paths.api_version)
    },
  )

  await t.test(
    'the preview snapshot loads settings and leaves task activity to its own route',
    async () => {
      assert.equal(paths.data_dir, dataDir)
      const before = upstream.mock.callCount()
      const response = await send('/__pivor/snapshot', {
        headers: { 'x-pivor-preview-token': token },
      })
      assert.equal(response.status, 200)
      const snapshot = JSON.parse(response.body)
      assert.equal(snapshot.cli_path, '/fixture/standalone/pivor')
      assert.deepEqual(snapshot.settings, settings)
      assert.deepEqual(snapshot.clis, cliStatuses)
      assert.equal(Object.hasOwn(snapshot, 'tasks'), false)
      assert.deepEqual(
        upstream.mock.calls
          .slice(before)
          .map(({ arguments: [url] }) => new URL(url).pathname)
          .sort(),
        ['/api/v1/clis', '/api/v1/health', '/api/v1/settings'],
      )
    },
  )

  const routes = [
    { method: 'GET', path: '/__pivor/history' },
    { method: 'PUT', path: '/__pivor/settings', body: '{}' },
    { method: 'POST', path: '/__pivor/history/cleanup', body: '{}' },
    { method: 'GET', path: '/api/v1/tasks/stream', stream: true },
    { method: 'GET', path: '/api/v1/logs/stream', stream: true },
  ]
  await t.test(
    'the preview preserves approval and sandbox settings on save',
    async () => {
      const before = upstream.mock.callCount()
      upstream.mock.mockImplementationOnce((_, options) =>
        Response.json(JSON.parse(options.body)),
      )
      const response = await send('/__pivor/settings', {
        method: 'PUT',
        headers: { 'x-pivor-preview-token': token },
        body: JSON.stringify(settings),
      })
      assert.equal(response.status, 200)
      assert.equal(upstream.mock.callCount(), before + 1)
      assert.deepEqual(JSON.parse(response.body), settings)
    },
  )

  await t.test('the preview preserves recorded DeepSeek directory counts', async () => {
    const response = await send(`/__pivor/tasks/${task.id}`, {
      headers: { 'x-pivor-preview-token': token },
    })
    assert.equal(response.status, 200)
    assert.deepEqual(JSON.parse(response.body), task)
  })

  await t.test('the preview forwards settings conflicts', async () => {
    const conflict = {
      code: 'settings_changed',
      message: 'Settings changed in another client',
    }
    upstream.mock.mockImplementationOnce(() =>
      Response.json(conflict, { status: 409 }),
    )
    const response = await send('/__pivor/settings', {
      method: 'PUT',
      headers: { 'x-pivor-preview-token': token },
      body: '{}',
    })
    assert.equal(response.status, 409)
    assert.deepEqual(JSON.parse(response.body), conflict)
  })

  for (const { method, path, body, stream } of routes) {
    await t.test(
      `${method} ${path} requires the preview credential and allowed host and origin`,
      async () => {
        const authorized = stream ? `${path}?preview_token=${token}` : path
        const credentials = stream ? {} : { 'x-pivor-preview-token': token }
        const before = upstream.mock.callCount()
        for (const denied of [
          { path },
          { path, headers: { origin } },
          stream
            ? { path: `${path}?preview_token=${'0'.repeat(64)}` }
            : { path, headers: { 'x-pivor-preview-token': '0'.repeat(64) } },
          {
            path: authorized,
            headers: { ...credentials, host: `localhost:${port}` },
          },
          {
            path: authorized,
            headers: { ...credentials, host: '127.0.0.1:1' },
          },
          {
            path: authorized,
            headers: { ...credentials, origin: 'http://other.example' },
          },
          { path: authorized, headers: { ...credentials, origin: 'null' } },
        ]) {
          const response = await send(denied.path, {
            method,
            body,
            headers: denied.headers,
          })
          assert.equal(response.status, 403)
        }
        assert.equal(upstream.mock.callCount(), before)
        const response = await send(authorized, {
          method,
          body,
          headers: method === 'GET' ? credentials : { ...credentials, origin },
        })
        assert.equal(response.status, 200)
        assert.equal(
          response.body,
          stream ? 'data: {"ok":true}\n\n' : '{"ok":true}',
        )
        assert.equal(upstream.mock.callCount(), before + 1)
        const [url, options] = upstream.mock.calls[before].arguments
        assert.equal(
          url,
          endpoint + (stream ? path : path.replace('/__pivor', '/api/v1')),
        )
        assert.equal(options.method ?? 'GET', method)
        assert.equal(options.body, body)
        assert.equal(options.headers.Authorization, `Bearer ${backendToken}`)
        assert.equal(options.headers['X-Pivor-Preview-Token'], undefined)
        assert.equal(options.redirect, 'error')
      },
    )
  }

  await t.test(
    'record routes preserve queries and forward only the declared methods and paths',
    async () => {
      for (const [method, path, body] of [
        ['GET', '/tasks?active=true'],
        ['GET', '/tasks?kind=context_summary'],
        ['GET', '/tasks?kind=standard'],
        ['GET', '/connections'],
        ['GET', '/connections?refresh=false'],
        ['GET', '/tasks/task-123?cursor=event-1&limit=20'],
        ['GET', '/tasks/task-123/diff'],
        ['GET', '/sessions?cwd=%2Fworkspace&limit=20'],
        ['GET', '/sessions/session-123?cursor=turn-1'],
        ['GET', '/sessions?kind=context_summary'],
        ['GET', '/sessions/session-123?kind=context_summary'],
        ['GET', '/sessions/session-123/worktree'],
        ['POST', '/sessions/session-123/worktree/cleanup', '{"discard":true}'],
        ['POST', '/tasks/task-123/cancel'],
        [
          'POST',
          '/tasks/task-123/approval',
          '{"request_id":"op","decision":"deny"}',
        ],
        ['POST', '/clis/models', '{"cli_id":"codex"}'],
        ['POST', '/connections/install', '{"target_cli_id":"codex"}'],
        ['POST', '/connections/check', '{"target_cli_id":"codex"}'],
      ]) {
        const before = upstream.mock.callCount()
        const response = await send(`/__pivor${path}`, {
          method,
          body,
          headers: { 'x-pivor-preview-token': token },
        })
        assert.equal(response.status, 200, `${method} ${path}`)
        assert.equal(upstream.mock.callCount(), before + 1)
        const [url, options] = upstream.mock.calls[before].arguments
        assert.equal(url, `${endpoint}/api/v1${path}`)
        assert.equal(options.method, method)
        assert.equal(options.body, body)
      }

      const before = upstream.mock.callCount()
      for (const [method, path] of [
        ['GET', '/tasks'],
        ['GET', '/tasks?active=false'],
        ['GET', '/tasks/task_123'],
        ['GET', '/tasks/:id'],
        ['GET', '/tasks/task-123/cancel'],
        ['POST', '/tasks/task-123'],
        ['GET', '/sessions/session-123/worktree/cleanup'],
        ['POST', '/sessions/session-123/worktree/cleanup?discard=true'],
        ['GET', '/sessions/%2e%2e/settings'],
        ['GET', '/sessions/session-123?cursor=one#other'],
        ['POST', '/connections/evidence'],
        ['DELETE', '/history'],
      ]) {
        const response = await send(`/__pivor${path}`, {
          method,
          headers: { 'x-pivor-preview-token': token },
        })
        assert.equal(response.status, 404, `${method} ${path}`)
      }
      assert.equal(upstream.mock.callCount(), before)
    },
  )

  await t.test(
    'request body limits count UTF-8 bytes before forwarding',
    async () => {
      const before = upstream.mock.callCount()
      const response = await send('/__pivor/settings', {
        method: 'PUT',
        body: '中'.repeat(400_000),
        headers: { 'x-pivor-preview-token': token },
      })
      assert.equal(response.status, 503)
      assert.match(response.body, /Request body is too large/)
      assert.equal(upstream.mock.callCount(), before)
    },
  )

  await t.test(
    'other direct API requests are rejected without a credential',
    async () => {
      const before = upstream.mock.callCount()
      for (const [method, path] of [
        ['GET', '/api/v1/history'],
        ['PUT', '/api/v1/settings'],
      ]) {
        const response = await send(path, { method })
        assert.equal(response.status, 403)
      }
      assert.equal(upstream.mock.callCount(), before)
    },
  )

  await t.test(
    'a new preview server issues a different credential',
    async () => {
      startPreview()
      const { body } = await send('/', { headers: navigation })
      assert.ok(pageToken(body))
      assert.notEqual(pageToken(body), token)
      const response = await send('/__pivor/history', {
        headers: { 'x-pivor-preview-token': token },
      })
      assert.equal(response.status, 403)
    },
  )
})
