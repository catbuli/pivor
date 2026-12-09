import { createHash } from 'node:crypto'
import {
  createReadStream,
  existsSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { extractChangelog } from './extract-changelog.mjs'
import { normalizeVersion } from './release-version.mjs'

const architectures = {
  aarch64: 'aarch64',
  arm64: 'aarch64',
  x86_64: 'x86_64',
  x64: 'x86_64',
  universal: 'universal',
}

function platformFromTarget(target) {
  if (!target) return null
  const match = target.match(/^(aarch64|x86_64|universal)-apple-darwin$/)
  if (match) return `darwin-${match[1]}`
  return null
}

function identifyAsset(name, defaultPlatform) {
  if (name.endsWith('.dmg')) {
    const arch = name.match(
      /(?:^|[-_])(aarch64|arm64|x86_64|x64|universal)\.dmg$/,
    )?.[1]
    if (!arch) {
      throw new Error(
        `Could not determine the macOS architecture of the DMG: ${name}`,
      )
    }
    return [`darwin-${architectures[arch]}`, 'dmg']
  }
  if (
    name.startsWith('pivor-') &&
    name.endsWith('.tar.gz') &&
    !name.endsWith('.app.tar.gz')
  ) {
    const arch = name.match(
      /^pivor-(aarch64|x86_64)-apple-darwin\.tar\.gz$/,
    )?.[1]
    if (!arch) {
      throw new Error(
        `Could not determine the macOS target of the CLI archive: ${name}`,
      )
    }
    return [`darwin-${arch}`, 'cli']
  }
  if (name.endsWith('.app.tar.gz')) {
    const arch = name.match(
      /(?:^|[-_])(aarch64|arm64|x86_64|x64|universal)(?:-apple-darwin)?\.app\.tar\.gz$/,
    )?.[1]
    const platform = arch ? `darwin-${architectures[arch]}` : defaultPlatform
    if (!platform) {
      throw new Error(
        `Could not determine the macOS architecture of the updater archive: ${name}`,
      )
    }
    return [platform, 'updater']
  }
}

async function describeAsset(directory, downloadUrl, name) {
  const hash = createHash('sha256')
  let size = 0
  for await (const chunk of createReadStream(join(directory, name))) {
    hash.update(chunk)
    size += chunk.length
  }
  return {
    name,
    url: `${downloadUrl}/${encodeURIComponent(name)}`,
    sha256: hash.digest('hex'),
    size,
  }
}

export async function buildReleaseManifest({
  version,
  tag,
  repo,
  assetsDir,
  notesUrl,
  notesFile,
  changelog,
  target,
  publishedAt = new Date().toISOString(),
}) {
  if (normalizeVersion(version) !== version) {
    throw new Error('--version must be an unprefixed SemVer version')
  }
  if (
    !/^[a-zA-Z0-9-]+\/[a-zA-Z0-9_.-]+$/.test(repo) ||
    /\/\.{1,2}$/.test(repo)
  ) {
    throw new Error('--repo must use the owner/repo format')
  }
  if (notesFile && changelog) {
    throw new Error('Use either --notes-file or --changelog')
  }
  if (target && !platformFromTarget(target)) {
    throw new Error(`Unsupported release target: ${target}`)
  }
  if (tag.replace(/^v/, '') !== version) {
    throw new Error(`Release tag ${tag} does not match version ${version}`)
  }
  if (
    !/^\d{4}-\d{2}-\d{2}T/.test(publishedAt) ||
    !Number.isFinite(Date.parse(publishedAt))
  ) {
    throw new Error('--published-at must be a valid ISO 8601 timestamp')
  }

  let notes
  if (notesFile) {
    const content = readFileSync(notesFile, 'utf8').trim()
    if (!content) throw new Error('The notes file is empty')
    notes = content
  } else if (changelog) {
    const extracted = extractChangelog(readFileSync(changelog, 'utf8'), version)
    if (!extracted)
      throw new Error(`Version ${version} was not found in ${changelog}`)
    notes = extracted
  }

  const baseUrl = `https://github.com/${repo}/releases`
  const encodedTag = encodeURIComponent(tag)
  const defaultPlatform = platformFromTarget(target)
  const assets = {}
  const platforms = {}
  const names = readdirSync(assetsDir, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => entry.name)
    .sort()

  for (const name of names) {
    if (
      name.endsWith('.app.tar.gz.sig') &&
      !names.includes(name.slice(0, -4))
    ) {
      throw new Error(`Orphan updater signature file: ${name}`)
    }
    const asset = identifyAsset(name, defaultPlatform)
    if (!asset) continue
    const [platform, kind] = asset
    const group = (assets[platform] ??= {})
    if (group[kind]) {
      throw new Error(
        `Multiple ${kind} artifacts for ${platform}: ${group[kind].name}, ${name}`,
      )
    }
    const described = await describeAsset(
      assetsDir,
      `${baseUrl}/download/${encodedTag}`,
      name,
    )
    if (kind === 'updater') {
      const sigPath = join(assetsDir, `${name}.sig`)
      if (!existsSync(sigPath)) {
        throw new Error(`Missing updater signature file for ${name}`)
      }
      const signature = readFileSync(sigPath, 'utf8').trim()
      if (!signature) {
        throw new Error(`Empty updater signature file for ${name}`)
      }
      group[kind] = { ...described, signature }
      platforms[platform] = {
        url: described.url,
        signature,
      }
    } else {
      group[kind] = described
    }
  }
  if (Object.keys(assets).length === 0) {
    throw new Error(
      'The artifact directory contains no DMG, CLI archive, or updater archive',
    )
  }
  if (platforms['darwin-universal']) {
    for (const arch of ['aarch64', 'x86_64']) {
      platforms[`darwin-${arch}`] ??= platforms['darwin-universal']
    }
  }

  return {
    version,
    tag,
    published_at: publishedAt,
    pub_date: publishedAt,
    release_url: `${baseUrl}/tag/${encodedTag}`,
    ...(notesUrl ? { notes_url: notesUrl } : {}),
    notes: notes ?? '',
    platforms,
    assets,
  }
}

async function generateManifest() {
  const required = ['version', 'tag', 'repo', 'assets-dir', 'output']
  const options = Object.fromEntries(
    [
      ...required,
      'notes-url',
      'notes-file',
      'changelog',
      'target',
      'published-at',
    ].map((name) => [name, { type: 'string' }]),
  )
  const { values } = parseArgs({ options })
  for (const name of required) {
    if (!values[name]?.trim()) {
      throw new Error(`Missing required option --${name}`)
    }
  }

  const manifest = await buildReleaseManifest({
    version: values.version,
    tag: values.tag,
    repo: values.repo,
    assetsDir: values['assets-dir'],
    notesUrl: values['notes-url'],
    notesFile: values['notes-file'],
    changelog: values.changelog,
    target: values.target,
    publishedAt: values['published-at'],
  })
  writeFileSync(values.output, `${JSON.stringify(manifest, null, 2)}\n`)
  console.log(`Release manifest written to ${values.output}`)
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    await generateManifest()
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  }
}
