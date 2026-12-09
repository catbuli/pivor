import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { DOMParser } from '@xmldom/xmldom'
import semver from 'semver'
import { unzipRaw } from 'unzipit'
import { maxBytes, readBytes, redact, repositoryFile, text } from './shared.mjs'
import { maxAttempts, nextAttempt } from './reports.mjs'

export function loadSources(root) {
  const sources = JSON.parse(
    readFileSync(join(root, 'scripts/upstream-watch/sources.json'), 'utf8'),
  )
  assert(Array.isArray(sources) && sources.length, 'Missing CLI sources')
  for (const source of sources) {
    assert(/^[a-z]+$/.test(source.id), 'Invalid CLI ID')
    text(source.name, 'source name')
    assert(
      Array.isArray(source.research_urls) && source.research_urls.length,
      'Missing official research URLs',
    )
  }
  return sources
}

function version(value) {
  const parsed = semver.valid(text(value, 'version').replace(/^v/, ''))
  assert(parsed, `Invalid version: ${value}`)
  return parsed
}

export function readBaselines(readme, sources) {
  const rows = readme.split(/\r?\n/).filter((line) => line.startsWith('|'))
  const row = rows.find((line) =>
    /^\|\s*(适配 CLI 版本|CLI 适配参考版本)\s*\|/.test(line),
  )
  assert(row, 'README.md is missing the CLI reference version row')
  const header = rows.find((line) =>
    sources.every((source) => line.includes(` ${source.name} `)),
  )
  assert(header, 'README.md is missing the CLI support matrix header')
  const columns = header
    .split('|')
    .slice(1, -1)
    .map((cell) => cell.trim())
  const values = row.split('|').slice(1, -1)
  return Object.fromEntries(
    sources.map((source) => {
      const cell = values[columns.indexOf(source.name)]
      const match = cell?.match(/`(v?\d+\.\d+\.\d+[^`]*)`/)
      assert(
        match,
        `README.md is missing the reference version for ${source.name}`,
      )
      return [source.id, version(match[1])]
    }),
  )
}

async function fetchText(
  url,
  token,
  fetcher,
  attempts = 3,
  accept = 'application/json',
) {
  const location = new URL(url)
  assert(location.protocol === 'https:', 'Upstream requests require HTTPS')
  const headers = {
    accept,
    'user-agent': 'pivor-upstream-watch',
  }
  if (location.hostname === 'api.github.com' && token)
    headers.authorization = `Bearer ${token}`
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    const response = await fetcher(location, {
      headers,
      signal: AbortSignal.timeout(20000),
    })
    if (
      (response.status === 429 || response.status >= 500) &&
      attempt + 1 < attempts
    ) {
      await response.body?.cancel()
      await new Promise((done) => setTimeout(done, (attempt + 1) * 1000))
      continue
    }
    assert(response.ok, `${location.href} returned HTTP ${response.status}`)
    return (await readBytes(response)).toString('utf8')
  }
}

async function fetchJson(...args) {
  return JSON.parse(await fetchText(...args))
}

async function bundledCli(url, id, fetcher) {
  const options = { signal: AbortSignal.timeout(30000), redirect: 'error' }
  const head = await fetcher(url, { ...options, method: 'HEAD' })
  const size = Number(head.headers.get('content-length'))
  assert(
    head.ok && Number.isSafeInteger(size) && size > 0,
    'Invalid desktop archive size',
  )
  let remaining = 2 * maxBytes
  const { entries } = await unzipRaw({
    getLength: async () => size,
    async read(start, length) {
      const end = start + length - 1
      remaining -= length
      assert(remaining >= 0 && start >= 0 && end < size, 'Invalid ZIP range')
      const res = await fetcher(url, {
        ...options,
        headers: { Range: `bytes=${start}-${end}` },
      })
      if (
        res.status !== 206 ||
        res.headers.get('content-range') !== `bytes ${start}-${end}/${size}`
      ) {
        await res.body?.cancel()
        throw new Error('Invalid ZIP range response')
      }
      return readBytes(res, length)
    },
  })
  const path = id === 'codex' ? 'codex-cli/codex-package.json' : 'glm/zcode.cjs'
  const file = entries.find((entry) =>
    entry.name.endsWith(`.app/Contents/Resources/${path}`),
  )
  assert(file && file.size <= 5 * maxBytes, `Missing or oversized ${path}`)
  if (id === 'codex') return version((await file.json()).version)
  const match = (await file.text()).match(
    /"(\d+\.\d+\.\d+[^"]*)",\w+="--target requires non-empty text\."/,
  )
  assert(match, 'Missing ZCode CLI version')
  return version(match[1])
}

async function desktopVersion({ id, desktop }, cached, fetcher) {
  if (id === 'claude') {
    const feed = await fetchJson(desktop, null, fetcher)
    const release = feed.releases?.find(
      (item) => item.version === feed.currentRelease,
    )
    return {
      version: version(feed.currentRelease),
      risk: integrationNote(release?.updateTo?.notes),
    }
  }
  const body = await fetchText(desktop, null, fetcher, 2, '*/*')
  let url
  let app
  if (id === 'codex') {
    assert(!/<!DOCTYPE/i.test(body), 'Invalid appcast')
    const xml = new DOMParser().parseFromString(body, 'application/xml')
    const field = (item, name) =>
      item.getElementsByTagName(`sparkle:${name}`)[0]?.textContent.trim()
    const latest = Array.from(xml.getElementsByTagName('item'))
      .filter(
        (item) =>
          field(item, 'hardwareRequirements') === 'arm64' &&
          !field(item, 'channel') &&
          !semver.prerelease(field(item, 'shortVersionString')),
      )
      .sort(
        (a, b) => Number(field(b, 'version')) - Number(field(a, 'version')),
      )[0]
    assert(latest, 'Missing Codex arm64 release')
    app = {
      version: version(field(latest, 'shortVersionString')),
      build: field(latest, 'version'),
      risk: integrationNote(
        latest.getElementsByTagName('description')[0]?.textContent,
      ),
    }
    url = Array.from(latest.childNodes)
      .find((node) => node.nodeName === 'enclosure')
      ?.getAttribute('url')
    assert(
      url?.startsWith(new URL('.', desktop).href) && url.endsWith('.zip'),
      'Unexpected Codex archive',
    )
  } else {
    const match = body.match(
      /https:\/\/cdn-zcode\.z\.ai\/zcode\/electron\/releases\/(\d+\.\d+\.\d+)\/macos-arm64\/ZCode-\1-mac-arm64\.dmg/,
    )
    assert(match, 'Missing ZCode arm64 release')
    app = { version: match[1] }
    url = match[0].replace(/\.dmg$/, '.zip')
  }
  if (cached?.version === app.version && cached.build === app.build)
    return { ...app, cli: cached.cli }
  try {
    app.cli = await bundledCli(url, id, fetcher)
  } catch (error) {
    app.gap = redact(error.message).slice(0, 200)
  }
  return app
}

function integrationNote(notes) {
  return notes
    ?.split(/\r?\n/)
    .find((line) =>
      /\b(MCP|CLI|skills?|sandbox|permissions?|authentication)\b/i.test(line),
    )
    ?.slice(0, 240)
}

export async function observeSource(
  source,
  { token, fetcher = fetch, cached } = {},
) {
  const result = await observeCli(source, token, fetcher)
  if (source.desktop) {
    result.desktop = await desktopVersion(source, cached, fetcher).catch(
      (error) => ({ gap: redact(error.message).slice(0, 200) }),
    )
  }
  return result
}

async function observeCli(source, token, fetcher) {
  if (source.type === 'npm') {
    const url = `https://registry.npmjs.org/-/package/${encodeURIComponent(source.package)}/dist-tags`
    const tags = await fetchJson(url, token, fetcher)
    const channels = Object.fromEntries(
      source.channels.map((channel) => {
        assert(
          tags[channel],
          `${source.package} is missing the ${channel} dist-tag`,
        )
        return [channel, version(tags[channel])]
      }),
    )
    return { kind: 'published_package', url, channels }
  }
  if (source.type === 'manifest') {
    const manifest = await fetchJson(source.url, token, fetcher)
    return {
      kind: 'published_manifest',
      url: source.url,
      version: version(manifest.version),
      download_url: text(manifest.url, 'manifest.url'),
      checksum: text(manifest.sha512, 'manifest.sha512'),
    }
  }
  if (source.type === 'github_releases') {
    const url = `https://api.github.com/repos/${source.repository}/releases?per_page=100`
    const releases = await fetchJson(url, token, fetcher)
    assert(Array.isArray(releases), 'Expected a GitHub releases list')
    const candidates = releases.filter(
      (release) =>
        !release.draft &&
        !release.prerelease &&
        semver.valid(release.tag_name?.replace(/^v/, '')),
    )
    for (const release of candidates)
      assert(
        Number.isFinite(Date.parse(release.published_at)),
        'Release has no publication date',
      )
    candidates.sort(
      (left, right) =>
        Date.parse(right.published_at) - Date.parse(left.published_at),
    )
    const release = candidates[0]
    assert(
      release,
      `${source.repository} has no stable release in the latest 100 releases`,
    )
    return {
      kind: 'published_release',
      url: release.html_url,
      version: version(release.tag_name),
      notes:
        typeof release.body === 'string' ? release.body.slice(0, 32000) : '',
      notes_truncated:
        typeof release.body === 'string' && release.body.length > 32000,
    }
  }
  assert(source.type === 'github_source', `Unknown source type: ${source.type}`)
  const query = new URLSearchParams({
    path: source.path,
    sha: source.branch,
    per_page: '1',
  })
  const commits = await fetchJson(
    `https://api.github.com/repos/${source.repository}/commits?${query}`,
    token,
    fetcher,
  )
  const commit = commits[0]?.sha
  assert(
    /^[a-f0-9]{40}$/.test(commit),
    `No source revision for ${source.repository}/${source.path}`,
  )
  const url = `https://raw.githubusercontent.com/${source.repository}/${commit}/${source.version_path}`
  const manifest = await fetchJson(url, token, fetcher)
  return {
    kind: 'source_revision',
    url: `https://github.com/${source.repository}/commit/${commit}`,
    version: version(manifest.version),
    commit,
  }
}

function versionChanges(observation, baseline, reviewed) {
  const current = observation.channels ?? { latest: observation.version }
  const previous = reviewed?.channels ?? { latest: reviewed?.version }
  const changes = Object.entries(current).flatMap(([channel, value]) => {
    const before = previous[channel] ?? baseline
    const changed = reviewed
      ? !semver.eq(value, before)
      : semver.gt(value, baseline) ||
        (observation.kind === 'published_release' &&
          !semver.eq(value, baseline))
    if (!changed || value === reviewed?.desktop?.cli) return []
    return [{ channel, from: before, to: value }]
  })
  const cli = observation.desktop?.cli
  const from = reviewed?.desktop?.cli ?? baseline
  if (
    cli &&
    cli !== from &&
    !Object.values(current).includes(cli) &&
    !Object.values(previous).includes(cli)
  )
    changes.push({ channel: '内置 CLI', from, to: cli })
  return changes
}

function describeVersion(observation) {
  return observation.channels
    ? JSON.stringify(observation.channels)
    : observation.version
}

export async function discoverSource(
  source,
  baseline,
  state,
  { observe, force, onProgress },
) {
  const id = source.id
  try {
    const observation = await observe(source, {
      token: process.env.GITHUB_TOKEN,
      cached: state.desktop?.[id],
    })
    const previous = state.entries[id]
    const reviewed =
      previous?.reviewed_observation ??
      (previous?.assessment === 'incomplete' ? null : previous?.observation)
    const changes = versionChanges(observation, baseline, reviewed)
    const paused =
      !force &&
      changes.length > 0 &&
      nextAttempt(state, id, observation).count > maxAttempts
    const needs_assessment = force || (changes.length > 0 && !paused)
    const plan = {
      cli_id: id,
      baseline,
      observation,
      changes,
      needs_assessment,
    }
    const compared = reviewed ? describeVersion(reviewed) : baseline
    const decision = paused
      ? '暂停自动重试，可强制评估'
      : force
        ? '强制评估'
        : changes.length
          ? '有版本变化'
          : '无版本更新'
    onProgress(
      `${source.name}：上游 ${describeVersion(observation)}，对比 ${compared}，${decision}`,
    )
    if (paused) return { ...plan, status: 'retry_paused' }
    if (!needs_assessment)
      return { ...plan, status: previous ? 'already_assessed' : 'no_update' }
    return {
      ...plan,
      force,
      reviewed: reviewed ? { ...reviewed, notes: undefined } : null,
      previous_failure: state.failures[id]?.message.slice(0, 500) ?? null,
      previous_incomplete_report:
        previous?.incomplete_report ?? previous?.gaps?.join('\n'),
    }
  } catch (error) {
    const message = redact(error.message).slice(0, 16000)
    onProgress(`${source.name}：查询失败，${message}`)
    return { cli_id: id, status: 'failed', message }
  }
}

export function adapterSource(root, source) {
  const path = `${source.adapter}/mod.rs`
  const lines = readFileSync(repositoryFile(root, path), 'utf8').split(/\r?\n/)
  return {
    path,
    code: lines.map((line, index) => `${index + 1} ${line}`).join('\n'),
  }
}

export async function upstreamEvidence(
  { source, observation, reviewed, changes },
  fetcher = fetch,
) {
  if (source.type === 'github_releases')
    return {
      url: observation.url,
      notes: observation.notes,
      truncated: observation.notes_truncated,
    }
  if (!source.repository)
    return { url: observation.url, gap: '仅有版本元数据，需补查官方变更说明' }
  const api = `https://api.github.com/repos/${source.repository}`
  const get = (path) =>
    fetchJson(`${api}/${path}`, process.env.GITHUB_TOKEN, fetcher, 1)
  if (source.type === 'github_source') {
    const from = reviewed?.commit
    const to = observation.commit
    assert(
      /^[a-f0-9]{40}$/.test(to) && (!from || /^[a-f0-9]{40}$/.test(from)),
      'Invalid source revision',
    )
    const diff = await get(
      from && from !== to ? `compare/${from}...${to}` : `commits/${to}`,
    )
    const files = (diff.files ?? []).filter((file) =>
      file.filename.startsWith(`${source.path}/`),
    )
    return {
      url: diff.html_url,
      scope: from && from !== to ? '版本间提交比较' : '仅目标提交',
      files: files.slice(0, 12).map(({ filename, patch }) => ({
        filename,
        patch: patch?.slice(0, 1600),
        truncated: !patch || patch.length > 1600,
      })),
      truncated: files.length > 12 || diff.files?.length >= 300,
    }
  }
  const releases = await get('releases?per_page=50')
  const targets = new Set(
    changes.length
      ? changes.map(({ to }) => to)
      : Object.values(observation.channels),
  )
  const notes = []
  let remaining = 24000
  const prefix = source.tag_prefix ?? 'v'
  const candidates = releases
    .filter((item) => !item.draft)
    .map(({ tag_name, html_url, body }) => ({
      version: semver.valid(
        tag_name.startsWith(prefix) ? tag_name.slice(prefix.length) : tag_name,
      ),
      url: html_url,
      body: body ?? '',
    }))
    .filter((item) => item.version)
  candidates.sort(
    (a, b) =>
      Number(targets.has(b.version)) - Number(targets.has(a.version)) ||
      semver.rcompare(a.version, b.version),
  )
  for (const { version, url, body } of candidates) {
    const target = targets.has(version)
    if (
      !target &&
      !changes.some(({ from, to }) =>
        semver.satisfies(version, `>${from} <${to}`, {
          includePrerelease: !!semver.prerelease(to),
        }),
      )
    )
      continue
    const excerpt = body.slice(0, Math.min(remaining, target ? 7000 : 2400))
    notes.push({
      version,
      url,
      notes: excerpt,
      truncated: excerpt.length < body.length,
    })
    remaining -= excerpt.length
    if (!remaining) break
  }
  return {
    scope: '最近 50 条发布记录中匹配的增量',
    notes,
    missing: [...targets].filter(
      (v) => !notes.some((item) => item.version === v && item.notes.trim()),
    ),
    truncated: remaining === 0,
  }
}
