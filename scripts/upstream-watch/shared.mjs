import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import {
  mkdirSync,
  realpathSync,
  renameSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path'

export const maxBytes = 4 * 1024 * 1024

export async function readBytes(response, limit = maxBytes) {
  const chunks = []
  let size = 0
  for await (const chunk of response.body) {
    size += chunk.length
    assert(
      size <= limit,
      `${response.url || 'Response'} exceeded the response limit`,
    )
    chunks.push(Buffer.from(chunk))
  }
  return Buffer.concat(chunks)
}

export function digest(value) {
  return createHash('sha256').update(JSON.stringify(value)).digest('hex')
}

export function saveJson(path, value) {
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(`${path}.tmp`, `${JSON.stringify(value, null, 2)}\n`)
  renameSync(`${path}.tmp`, path)
}

export function text(value, field) {
  assert(typeof value === 'string' && value.trim(), `${field} must be nonempty`)
  assert(value.length <= 16000, `${field} is too long`)
  return value.trim()
}

export function repositoryFile(root, path) {
  assert(
    typeof path === 'string' && !isAbsolute(path),
    'Expected a relative path',
  )
  const actual = realpathSync(resolve(root, path))
  const location = relative(realpathSync(root), actual)
  assert(
    location && !location.startsWith(`..${sep}`) && location !== '..',
    'Path outside repository',
  )
  assert(
    !isAbsolute(location) && statSync(actual).isFile(),
    'Expected a repository file',
  )
  return actual
}

export function redact(value) {
  let result = String(value)
  for (const [key, secret] of Object.entries(process.env)) {
    if (/(KEY|TOKEN|PASSWORD|MAIL_CONNECTION)/.test(key) && secret?.length >= 8)
      result = result.split(secret).join('[redacted]')
  }
  return result
}
