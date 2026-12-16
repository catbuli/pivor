import { defineConfig, mergeConfig, type Plugin } from 'vite'
import { randomBytes, timingSafeEqual } from 'node:crypto'
import { execFile } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import type { IncomingMessage, ServerResponse } from 'node:http'
import { resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { promisify } from 'node:util'
import baseConfig from './vite.base.config.ts'

type Discovery = { endpoint: string; token: string; api_version: number }
type RuntimePaths = { data_dir: string; cli_path: string; api_version: number }
type Route = { method: string; path: string; query?: true | string }

class PreviewServiceError extends Error {
  constructor(
    readonly status: number,
    readonly code: string | undefined,
    message: string,
  ) {
    super(message)
  }
}

const routes: Route[] = [
  { method: 'GET', path: '/service' },
  { method: 'GET', path: '/history' },
  { method: 'GET', path: '/connections' },
  { method: 'GET', path: '/connections', query: '?refresh=false' },
  { method: 'GET', path: '/tasks', query: '?active=true' },
  { method: 'GET', path: '/tasks', query: '?kind=standard' },
  { method: 'GET', path: '/tasks', query: '?kind=context_summary' },
  { method: 'GET', path: '/tasks/:id', query: true },
  { method: 'GET', path: '/tasks/:id/diff', query: true },
  { method: 'GET', path: '/sessions', query: true },
  { method: 'GET', path: '/sessions/:id', query: true },
  { method: 'GET', path: '/sessions/:id/worktree', query: true },
  { method: 'POST', path: '/connections/install' },
  { method: 'POST', path: '/connections/check' },
  { method: 'POST', path: '/clis/executables' },
  { method: 'POST', path: '/clis/models' },
  { method: 'POST', path: '/history/preview' },
  { method: 'POST', path: '/history/cleanup' },
  { method: 'POST', path: '/sessions/:id/worktree/cleanup' },
  { method: 'POST', path: '/tasks/:id/cancel' },
  { method: 'POST', path: '/tasks/:id/approval' },
  { method: 'PUT', path: '/settings' },
]

const root = resolve(import.meta.dirname, '../..')
const previewHost = '127.0.0.1'
const previewApi = '/__pivor'
const taskStream = '/api/v1/tasks/stream'
const logStream = '/api/v1/logs/stream'
async function runtimePaths() {
  const { stdout } = await promisify(execFile)(
    'cargo',
    ['run', '--quiet', '--locked', '-p', 'pivor-cli', '--', 'paths'],
    { cwd: root },
  )
  return JSON.parse(stdout) as RuntimePaths
}

export default defineConfig(() => {
  return mergeConfig(baseConfig, {
    plugins: [localPreview()],
    server: { host: previewHost, port: 1420, strictPort: true },
    clearScreen: false,
  })
})

async function readDiscovery(paths: RuntimePaths): Promise<Discovery> {
  const discovery = JSON.parse(
    await readFile(resolve(paths.data_dir, 'runtime.json'), 'utf8'),
  ) as Partial<Discovery>
  if (!paths.api_version || discovery.api_version !== paths.api_version)
    throw new PreviewServiceError(
      503,
      'incompatible_service',
      'Restart the service with the current Pivor build',
    )
  if (
    typeof discovery.endpoint !== 'string' ||
    !/^http:\/\/127\.0\.0\.1:\d+$/.test(discovery.endpoint) ||
    typeof discovery.token !== 'string' ||
    !discovery.token
  )
    throw new Error('Invalid service discovery')
  return discovery as Discovery
}

function localPreview(): Plugin {
  let pending: Promise<RuntimePaths> | undefined
  function getPaths() {
    pending ??= runtimePaths().catch((error) => {
      pending = undefined
      throw error
    })
    return pending
  }
  return {
    name: 'pivor-local-preview',
    apply: 'serve',
    configureServer(server) {
      const token = randomBytes(32).toString('hex')
      const expectedToken = Buffer.from(token)
      server.middlewares.use(async (request, response, next) => {
        const url = request.url ?? ''
        const pathname = url.split('?', 1)[0]
        const isPreviewApi =
          pathname === previewApi || pathname.startsWith(`${previewApi}/`)
        const isApi = pathname === '/api' || pathname.startsWith('/api/')
        const isPage =
          request.method === 'GET' &&
          (pathname === '/' || pathname === '/index.html') &&
          request.headers['sec-fetch-mode'] === 'navigate' &&
          request.headers['sec-fetch-dest'] === 'document' &&
          (request.headers['sec-fetch-site'] === 'none' ||
            request.headers['sec-fetch-site'] === 'same-origin')
        if (!isPreviewApi && !isApi && !isPage) return next()

        const address = server.httpServer?.address()
        const host =
          address &&
          typeof address === 'object' &&
          address.address === previewHost
            ? `${previewHost}:${address.port}`
            : undefined
        const origin = request.headers.origin
        if (
          !host ||
          request.headers.host !== host ||
          (origin !== undefined && origin !== `http://${host}`)
        ) {
          response.writeHead(403, { 'Content-Type': 'application/json' }).end(
            JSON.stringify({
              message: 'This preview host or origin is not allowed',
            }),
          )
          return
        }

        if (isPage) {
          try {
            const html = await readFile(
              resolve(server.config.root, 'index.html'),
              'utf8',
            )
            const transformed = await server.transformIndexHtml(
              '/index.html',
              html,
              url,
            )
            response
              .writeHead(200, {
                'Content-Type': 'text/html; charset=utf-8',
                'Cache-Control': 'no-store',
              })
              .end(
                transformed.replace(
                  '</head>',
                  `<meta name="pivor-preview-token" content="${token}"></head>`,
                ),
              )
          } catch (error) {
            next(error)
          }
          return
        }

        const isStream = pathname === taskStream || pathname === logStream
        const credential = isStream
          ? new URLSearchParams(url.slice(pathname.length)).get('preview_token')
          : request.headers['x-pivor-preview-token']
        const received =
          typeof credential === 'string' ? Buffer.from(credential) : null
        if (
          !received ||
          received.length !== expectedToken.length ||
          !timingSafeEqual(received, expectedToken)
        ) {
          response.writeHead(403, { 'Content-Type': 'application/json' }).end(
            JSON.stringify({
              message: 'Invalid preview credential. Reload the preview page',
            }),
          )
          return
        }

        if (isPreviewApi) {
          await proxyPreviewApi(
            url.slice(previewApi.length),
            request,
            response,
            getPaths,
          )
          return
        }
        if (!isStream || request.method !== 'GET') {
          response.writeHead(404).end()
          return
        }
        const abort = new AbortController()
        response.once('close', () => abort.abort())
        try {
          const discovery = await readDiscovery(await getPaths())
          const upstream = await fetch(`${discovery.endpoint}${pathname}`, {
            headers: {
              Authorization: `Bearer ${discovery.token}`,
              Accept: 'text/event-stream',
            },
            redirect: 'error',
            signal: abort.signal,
          })
          if (
            !upstream.ok ||
            !upstream.body ||
            upstream.headers.get('Content-Type') !== 'text/event-stream'
          ) {
            await upstream.body?.cancel()
            response.writeHead(503).end()
            return
          }
          response.writeHead(200, {
            'Content-Type': 'text/event-stream',
            'Cache-Control': 'no-store',
            'X-Accel-Buffering': 'no',
          })
          response.flushHeaders()
          await pipeline(upstream.body, response, { signal: abort.signal })
        } catch {
          if (response.destroyed) return
          if (response.headersSent) response.destroy()
          else response.writeHead(503).end()
        }
      })
    },
  }
}

async function proxyPreviewApi(
  path: string,
  request: IncomingMessage,
  response: ServerResponse,
  getPaths: () => Promise<RuntimePaths>,
) {
  response.setHeader('Content-Type', 'application/json')
  response.setHeader('Cache-Control', 'no-store')
  const snapshot = path === '/snapshot' && request.method === 'GET'
  if (!snapshot && !allowedRoute(request.method ?? 'GET', path)) {
    response.statusCode = 404
    response.end(JSON.stringify({ message: 'Endpoint not found' }))
    return
  }
  try {
    const paths = await getPaths()
    const discovery = await readDiscovery(paths)
    const call = async (endpoint: string, method = 'GET', body?: string) => {
      const result = await fetch(`${discovery.endpoint}/api/v1${endpoint}`, {
        method,
        headers: {
          Authorization: `Bearer ${discovery.token}`,
          'Content-Type': 'application/json',
        },
        body,
        redirect: 'error',
      })
      const value = await result.json()
      if (!result.ok)
        throw new PreviewServiceError(
          result.status,
          typeof value.code === 'string' ? value.code : undefined,
          value.message ?? 'Service request failed',
        )
      return value
    }
    if (snapshot) {
      const [health, settings, clis] = await Promise.all(
        ['/health', '/settings', '/clis'].map((path) => call(path)),
      )
      response.end(
        JSON.stringify({
          health,
          settings,
          clis,
          cli_path: health.mcp_command ?? paths.cli_path,
        }),
      )
    } else {
      const body =
        request.method === 'GET' || path.endsWith('/cancel')
          ? undefined
          : await readBody(request)
      response.end(JSON.stringify(await call(path, request.method, body)))
    }
  } catch (error) {
    const serviceError =
      error instanceof PreviewServiceError ? error : undefined
    response.statusCode = serviceError?.status ?? 503
    response.end(
      JSON.stringify({
        code: serviceError?.code,
        message:
          error instanceof Error
            ? error.message
            : 'Could not connect to the service. Start it with pivor serve',
      }),
    )
  }
}

function allowedRoute(method: string, path: string) {
  if (path.includes('#')) return false
  const pathname = path.split('?', 1)[0]
  const query = path.slice(pathname.length)
  const segments = pathname.split('/')
  if (
    (segments[1] === 'sessions' || segments[1] === 'tasks') &&
    segments[2] !== undefined
  ) {
    if (!/^[a-zA-Z0-9-]+$/.test(segments[2])) return false
    segments[2] = ':id'
  }
  const pattern = segments.join('/')
  return routes.some(
    (route) =>
      route.method === method &&
      route.path === pattern &&
      (route.query === true || query === (route.query ?? '')),
  )
}

async function readBody(request: IncomingMessage) {
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of request) {
    size += Buffer.byteLength(chunk)
    if (size > 1024 * 1024) throw new Error('Request body is too large')
    chunks.push(Buffer.from(chunk))
  }
  return Buffer.concat(chunks).toString('utf8')
}
