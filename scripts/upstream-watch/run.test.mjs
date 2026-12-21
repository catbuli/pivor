import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import {
  readdirSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { test } from 'node:test'
import { collectAssessments, discoverySummary, runWatch } from './run.mjs'
import { acknowledgeMail, loadState, markdownReport } from './reports.mjs'
import {
  loadSources,
  observeSource,
  readBaselines,
  upstreamEvidence,
} from './sources.mjs'

const projectRoot = resolve(import.meta.dirname, '../..')

const source = {
  id: 'codex',
  name: 'Codex',
  type: 'npm',
  package: '@openai/codex',
  channels: ['latest', 'alpha'],
  adapter: 'crates/service/src/adapters/codex',
  research_urls: ['https://github.com/openai/codex'],
}
const observation = {
  kind: 'published_package',
  url: 'https://registry.npmjs.org/-/package/%40openai%2Fcodex/dist-tags',
  channels: { latest: '1.0.0', alpha: '1.1.0-alpha.1' },
}

function fixture(t, sources = [source]) {
  const root = mkdtempSync(join(tmpdir(), 'pivor-upstream-test-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  for (const path of [
    'scripts/upstream-watch',
    ...sources.map((item) => item.adapter),
  ])
    mkdirSync(join(root, path), { recursive: true })
  writeFileSync(
    join(root, 'README.md'),
    `| 功能 | ${sources.map((item) => item.name).join(' | ')} |\n| --- | ${sources.map(() => '---').join(' | ')} |\n| 适配 CLI 版本 | ${sources.map(() => '`1.0.0`').join(' | ')} |\n`,
  )
  writeFileSync(
    join(root, 'scripts/upstream-watch/sources.json'),
    JSON.stringify(sources),
  )
  writeFileSync(
    join(root, 'scripts/upstream-watch/task.md'),
    'Review upstream changes',
  )
  for (const item of sources)
    writeFileSync(join(root, `${item.adapter}/mod.rs`), 'fn main() {}\n')
  execFileSync('git', ['init', '--quiet'], { cwd: root })
  execFileSync('git', ['add', '.'], { cwd: root })
  execFileSync(
    'git',
    [
      '-c',
      'user.name=Upstream Test',
      '-c',
      'user.email=upstream-test@example.invalid',
      '-c',
      'commit.gpgsign=false',
      'commit',
      '--quiet',
      '-m',
      'fixture',
    ],
    { cwd: root },
  )
  return {
    root,
    output: join(root, 'output'),
    observe: async () => structuredClone(observation),
    onProgress: () => {},
  }
}

function report(assessment = 'action_required') {
  if (assessment === 'no_action')
    return '评估结果：无需修改\n\n### 查阅依据\n\n官方参数未变。'
  if (assessment === 'incomplete')
    return '评估结果：待核实\n\n官方迁移指南暂时不可用。'
  return '评估结果：需要处理\n\n### 续接行为需要调整\n\n核对新版参数并进行旧会话续接验收。'
}

test('README baseline parsing supports prereleases and refuses missing versions', () => {
  const readme =
    '| 功能 | Codex |\r\n| CLI 适配参考版本 | `v1.2.3-alpha.10`（独立 CLI） |\r\n'
  assert.deepEqual(readBaselines(readme, [source]), { codex: '1.2.3-alpha.10' })
  assert.throws(
    () => readBaselines('| 功能 | Codex |', [source]),
    /reference version row/,
  )
})

test('desktop releases share the CLI review and only new CLI versions trigger it', async (t) => {
  const context = fixture(t)
  const current = structuredClone(observation)
  current.desktop = {
    version: '26.1.1',
    build: '1',
    cli: current.channels.latest,
  }
  const reviewed = []
  const check = () =>
    runWatch({
      ...context,
      observe: async () => structuredClone(current),
      execute: async (prompt) => {
        const data = JSON.parse(prompt.split('本轮上下文\n\n')[1])
        reviewed.push(data.version_changes.map(({ to }) => to))
        return report('no_action')
      },
    })
  await check()
  acknowledgeMail(context.output)
  current.desktop.build = '2'
  assert.equal((await check()).mail_required, false)
  current.desktop.version = '26.1.2'
  assert.equal((await check()).mail_required, false)
  current.desktop.cli = '1.0.1'
  assert.equal((await check()).mail_required, true)
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /内置 CLI 1\.0\.0 → 1\.0\.1/,
  )
  acknowledgeMail(context.output)
  current.channels.latest = '1.0.1'
  assert.equal((await check()).mail_required, false)
  current.channels.latest = current.desktop.cli = '1.0.2'
  await check()
  assert.deepEqual(reviewed, [['1.1.0-alpha.1'], ['1.0.1'], ['1.0.2']])
})

test('cached desktop builds skip ZIP requests and archive failures leave npm usable', async () => {
  const desktop = 'https://example.invalid/appcast.xml'
  const cached = { version: '26.1.1', build: '1', cli: '1.0.0' }
  const xml = `<rss xmlns:sparkle="urn:sparkle"><channel><item>
    <sparkle:version>1</sparkle:version><sparkle:shortVersionString>26.1.1</sparkle:shortVersionString>
    <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
    <enclosure url="https://example.invalid/app.zip"/>
  </item></channel></rss>`
  const fetcher = async (url) => {
    if (String(url) === desktop) return new Response(xml)
    if (String(url) === observation.url)
      return Response.json(observation.channels)
    throw new Error('ZIP unavailable')
  }
  const item = { ...source, desktop }
  assert.equal(
    (await observeSource(item, { cached, fetcher })).desktop.cli,
    cached.cli,
  )
  const result = await observeSource(item, { fetcher })
  assert.equal(result.desktop.gap, 'ZIP unavailable')
  assert.deepEqual(result.channels, observation.channels)
})

test('source readers preserve channels and distinguish published releases from source revisions', async () => {
  const requests = []
  const fetcher = async (url, options) => {
    requests.push({ url: String(url), headers: options.headers })
    if (String(url).includes('dist-tags'))
      return Response.json({ latest: '1.0.0', alpha: '1.1.0-alpha.1' })
    if (String(url).includes('/releases?'))
      return Response.json([
        { tag_name: 'v9.0.0', prerelease: true },
        { tag_name: 'v2.0.0', draft: true },
        {
          tag_name: 'v1.2.3',
          html_url: 'https://github.com/vendor/cli/releases/tag/v1.2.3',
          body: 'notes',
          published_at: '2026-12-11T00:00:00Z',
        },
        {
          tag_name: 'v2026.9.24',
          html_url: 'https://github.com/vendor/cli/releases/tag/v2026.9.24',
          published_at: '2026-09-24T00:00:00Z',
        },
      ])
    if (String(url).includes('/commits?'))
      return Response.json([{ sha: 'a'.repeat(40) }])
    if (String(url).includes('raw.githubusercontent'))
      return Response.json({ version: '0.18.4' })
    return Response.json({
      version: '1.5.29',
      url: 'https://example.invalid/cli.tgz',
      sha512: 'checksum',
    })
  }
  const options = { fetcher, token: 'fixture-github-token' }
  assert.deepEqual(await observeSource(source, options), observation)
  assert.equal(
    (
      await observeSource(
        { type: 'github_releases', repository: 'vendor/cli' },
        options,
      )
    ).version,
    '1.2.3',
  )
  assert.equal(
    (
      await observeSource(
        { type: 'manifest', url: 'https://example.invalid/manifest.json' },
        options,
      )
    ).kind,
    'published_manifest',
  )
  const revision = await observeSource(
    {
      type: 'github_source',
      repository: 'vendor/cli',
      path: 'apps/cli',
      branch: 'main',
      version_path: 'apps/cli/package.json',
    },
    options,
  )
  assert.equal(revision.kind, 'source_revision')
  assert.equal(revision.commit, 'a'.repeat(40))
  assert(
    requests
      .filter((request) => request.url.startsWith('https://api.github.com/'))
      .every(
        (request) =>
          request.headers.authorization === 'Bearer fixture-github-token',
      ),
  )
  assert(
    requests
      .filter((request) => !request.url.startsWith('https://api.github.com/'))
      .every((request) => !request.headers.authorization),
  )
  await assert.rejects(
    observeSource(source, {
      fetcher: async () => Response.json({ latest: '1.0.0' }),
    }),
    /missing the alpha/,
  )
  await assert.rejects(
    observeSource(source, {
      fetcher: async () => new Response('', { status: 403 }),
    }),
    /HTTP 403/,
  )
})

test('prefetch filters releases by channel range, flags missing notes and reuses discovery data', async () => {
  const releases = await upstreamEvidence(
    {
      source: { ...source, repository: 'openai/codex', tag_prefix: 'rust-v' },
      observation,
      changes: [{ from: '1.0.0', to: '1.1.0-alpha.1' }],
    },
    async (url) => {
      assert.match(String(url), /openai\/codex\/releases\?per_page=50/)
      return Response.json(
        ['1.0.0', '1.0.1', '1.1.0-alpha.1', '1.2.0'].map((v) => ({
          tag_name: `rust-v${v}`,
          body: v === '1.0.1' ? 'changes' : '',
        })),
      )
    },
  )
  assert.deepEqual(
    releases.notes.map((item) => item.version),
    ['1.1.0-alpha.1', '1.0.1'],
  )
  assert.deepEqual(releases.missing, ['1.1.0-alpha.1'])
  const reused = await upstreamEvidence(
    {
      source: { type: 'github_releases' },
      observation: { notes: 'already available' },
    },
    () => assert.fail('must reuse notes'),
  )
  assert.equal(reused.notes, 'already available')
  const from = 'a'.repeat(40)
  const to = 'b'.repeat(40)
  const diff = await upstreamEvidence(
    {
      source: {
        type: 'github_source',
        repository: 'vendor/cli',
        path: 'apps/cli',
      },
      reviewed: { commit: from },
      observation: { commit: to },
    },
    async (url) => {
      assert(String(url).endsWith(`/compare/${from}...${to}`))
      return Response.json({
        files: [
          { filename: 'apps/cli/main.ts', patch: '+change' },
          { filename: 'unrelated' },
        ],
      })
    },
  )
  assert.deepEqual(
    diff.files.map((file) => file.patch),
    ['+change'],
  )
})

test('deepseek evidence matches dsh-v tags across the target, range and baseline', async () => {
  const deepseek = loadSources(projectRoot).find(
    (source) => source.id === 'deepseek',
  )
  assert.equal(deepseek.tag_prefix, 'dsh-v')
  const releases = [
    { tag_name: 'dsh-v0.3.0-rc.4', body: 'target notes' },
    { tag_name: 'dsh-v0.3.0-rc.3', body: 'prerelease notes' },
    { tag_name: 'dsh-v0.2.3', body: 'stable notes' },
    { tag_name: 'dsh-v0.2.2-rc.5', body: 'baseline notes' },
    { tag_name: 'v1.0.0', body: 'unprefixed notes' },
  ]
  const current = { channels: { latest: '0.2.2', next: '0.3.0-rc.4' } }
  const changes = [{ channel: 'next', from: '0.2.2-rc.5', to: '0.3.0-rc.4' }]
  const fetcher = async (url) => {
    assert.match(
      String(url),
      /deepseek-ai\/deepseek-harness\/releases\?per_page=50/,
    )
    return Response.json(releases)
  }
  const evidence = await upstreamEvidence(
    { source: deepseek, observation: current, changes },
    fetcher,
  )
  assert.deepEqual(
    evidence.notes.map((item) => item.version),
    ['0.3.0-rc.4', '0.3.0-rc.3', '0.2.3'],
  )
  assert.deepEqual(evidence.missing, [])
  const { tag_prefix, ...legacy } = deepseek
  const legacyEvidence = await upstreamEvidence(
    { source: legacy, observation: current, changes },
    fetcher,
  )
  assert.deepEqual(legacyEvidence.notes, [])
  assert.deepEqual(legacyEvidence.missing, ['0.3.0-rc.4'])
})

test('antigravity keeps manifest versions and researches the official changelog', async (t) => {
  const antigravity = loadSources(projectRoot).find(
    (source) => source.id === 'antigravity',
  )
  const context = fixture(t, [antigravity])
  const changelog =
    'https://raw.githubusercontent.com/google-antigravity/antigravity-cli/refs/heads/main/CHANGELOG.md'
  let assessed
  await runWatch({
    ...context,
    observe: async (source) => {
      assert.equal(source.type, 'manifest')
      return {
        kind: 'published_manifest',
        url: 'https://example.invalid/manifest.json',
        version: '1.6.0',
        download_url: 'https://example.invalid/cli.tgz',
        checksum: 'checksum',
      }
    },
    execute: async (prompt) => {
      assessed = JSON.parse(prompt.split('本轮上下文\n\n')[1])
      return report('no_action')
    },
  })
  assert.equal(assessed.observation.kind, 'published_manifest')
  assert(assessed.research_urls.includes(changelog))
  assert(assessed.research_urls.includes('https://antigravity.google/cli/'))
})

test('only changed versions receive numbered source and evidence, with gaps on lookup failure', async (t) => {
  const context = fixture(t)
  let requests = 0
  const evidence = async () => {
    requests += 1
    throw new Error('unavailable release notes')
  }
  const execute = async (prompt, options) => {
    assert.equal(options.timeoutMs, undefined)
    const data = JSON.parse(prompt.split('本轮上下文\n\n')[1])
    assert.equal(data.adapter_source.path, `${source.adapter}/mod.rs`)
    assert.match(data.adapter_source.code, /^1 fn main/)
    assert.equal(data.upstream_evidence.gap, 'unavailable release notes')
    assert(!('limits' in data))
    assert(!('time_budget_seconds' in data))
    return report()
  }
  await runWatch({ ...context, discover: true, evidence, execute })
  assert.equal(requests, 0)
  assert.equal((await runWatch({ ...context, evidence, execute })).failed, 0)
  await runWatch({ ...context, evidence, execute })
  assert.equal(requests, 1)
})

test('Markdown verdicts accept headings and bold text without rewriting the body', () => {
  for (const assessment of ['action_required', 'no_action', 'incomplete']) {
    const markdown = report(assessment)
    assert.deepEqual(markdownReport(markdown), { assessment, markdown })
  }
  assert.equal(
    markdownReport('### **评估结果**: 无需修改').assessment,
    'no_action',
  )
  assert.throws(() => markdownReport('  \n'), /没有返回报告/)
})

test('short introductions and headings preserve the actual verdict and report', () => {
  for (const assessment of ['action_required', 'no_action', 'incomplete']) {
    for (const intro of [
      '已完成源码核对，出具结论。',
      '## 评估结论',
      '核对完毕。\n\n## 评估结论',
    ]) {
      const markdown = `${intro}\n\n${report(assessment)}`
      assert.deepEqual(markdownReport(markdown), { assessment, markdown })
    }
  }
})

test('conflicts, examples and late verdicts do not establish a review', () => {
  for (const markdown of [
    '评估结果：无需修改\n\n### 复核\n\n评估结果：需要处理',
    '评估结果：需要处理\n评估结果：无需修改',
    '示例\n\n~~~md\n评估结果：无需修改\n~~~',
    '- 示例\n  ~~~md\n  评估结果：无需修改\n  ~~~',
    '引用\n\n> 评估结果：无需修改',
    '正文\n\n更多内容\n\n结尾\n评估结果：无需修改',
    `${'说明'.repeat(130)}\n评估结果：无需修改`,
  ]) {
    assert.equal(markdownReport(markdown).assessment, 'incomplete')
  }
  const markdown = '评估结果：无需修改\n\n~~~\n评估结果：需要处理\n~~~'
  assert.equal(markdownReport(markdown).assessment, 'no_action')
})

test('a prefaced no-action review advances the version and sends the short summary', async (t) => {
  const context = fixture(t)
  const execute = async () => `已完成源码核对。\n\n${report('no_action')}`
  await runWatch({ ...context, execute })
  const mail = readFileSync(join(context.output, 'mail.md'), 'utf8')
  assert.match(mail, /源码审查未发现需要修改 Pivor 的地方/)
  assert.doesNotMatch(mail, /待核实/)
  const next = await runWatch({ ...context, discover: true })
  assert.equal(next.results[0].needs_assessment, false)
})

test('unexpected prose stays in the report and mail, without advancing the reviewed version', async (t) => {
  const context = fixture(t)
  const markdown =
    '核对完成。以下为最终报告：\n\n### 主要变化\n\n`--resume` 行为待核对。\n\n```json\n{"sample":true}\n```'
  const result = await runWatch({ ...context, execute: async () => markdown })
  assert.equal(result.failed, 0)
  assert.equal(result.mail_required, true)
  for (const file of ['codex-report.md', 'mail.md']) {
    const contents = readFileSync(join(context.output, file), 'utf8')
    assert(contents.includes('评估结果：待核实'))
    assert(contents.includes(markdown))
  }
  assert(!existsSync(join(context.output, 'codex-report.json')))
  const next = await runWatch({ ...context, discover: true })
  assert.equal(next.results[0].needs_assessment, true)
  assert.equal(next.results[0].reviewed, null)
  assert(next.results[0].previous_incomplete_report.includes(markdown))
})

test('discovery uses real entry points without calling the model or advancing state', async (t) => {
  const context = fixture(t)
  const result = await runWatch({
    ...context,
    discover: true,
    execute: async () => assert.fail('Model must not run'),
  })
  assert.equal(result.results[0].needs_assessment, true)
  assert.equal(result.mail_required, false)
  assert(!existsSync(join(context.output, 'state.json')))
})

test('discovery and check share version gating and skip unchanged versions on their first run', async (t) => {
  const context = fixture(t)
  let queries = 0
  const options = {
    ...context,
    observe: async () => {
      queries += 1
      return {
        ...observation,
        channels: { latest: '0.9.0', alpha: '1.0.0' },
      }
    },
    execute: async () =>
      assert.fail('Unchanged versions must not call the model'),
  }
  const discovered = await runWatch({ ...options, discover: true })
  assert.equal(discovered.results[0].needs_assessment, false)
  assert.deepEqual(discovered.results[0].changes, [])
  assert(!existsSync(join(context.output, 'state.json')))
  const checked = await runWatch(options)
  assert.equal(queries, 2)
  assert.equal(checked.results[0].status, 'no_update')
  assert.equal(checked.mail_required, false)
  assert.deepEqual(loadState(join(context.output, 'state.json')).entries, {})
  writeFileSync(
    join(context.root, `${source.adapter}/mod.rs`),
    'fn main() { let _changed = true; }\n',
  )
  assert.equal((await runWatch(options)).mail_required, false)
})

test('switching models reuses reviewed versions and force runs only the selected model', async (t) => {
  const context = fixture(t)
  const calls = []
  const execute = async (_, options) => {
    calls.push(options.model)
    return report('no_action')
  }
  const first = await runWatch({ ...context, execute, model: 'deepseek-flash' })
  const check = await runWatch({ ...context, execute })
  assert.deepEqual(calls, ['deepseek-flash'])
  assert.match(
    discoverySummary(check.results, 'check', 'glm-5.3-flash'),
    /Skipped glm-5\.3-flash.*force[\s\S]*Unchanged/,
  )
  const plan = await runWatch({ ...context, discover: true, force: true })
  assert.match(
    discoverySummary(plan.results, 'discover', 'glm-5.3-flash'),
    /Versions only/,
  )
  assert.match(
    discoverySummary(plan.results, 'check', 'glm-5.3-flash'),
    /Queued for glm-5\.3-flash via Claude Code/,
  )
  const forced = await runWatch({ ...context, execute, force: true })
  assert.notEqual(first.results[0].signature, forced.results[0].signature)
  assert.equal(forced.results[0].model, 'glm-5.3-flash')
  await runWatch({ ...context, execute, force: true, model: 'glm-5.3' })
  assert.deepEqual(calls, ['deepseek-flash', 'glm-5.3-flash', 'glm-5.3'])
})

test('baseline review compares all channels from README and leaves scheduled state intact', async (t) => {
  const context = fixture(t)
  const statePath = join(context.output, 'state.json')
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  const current = {
    ...observation,
    channels: { latest: '1.2.0', alpha: '1.3.0-alpha.1' },
  }
  context.observe = async () => structuredClone(current)
  await runWatch({ ...context, execute: async () => report() })
  acknowledgeMail(context.output)
  const saved = readFileSync(statePath, 'utf8')
  const plan = await runWatch({
    ...context,
    discover: true,
    fromBaseline: true,
  })
  const expected = [
    { channel: 'latest', from: '1.0.0', to: '1.2.0' },
    { channel: 'alpha', from: '1.0.0', to: '1.3.0-alpha.1' },
  ]
  assert.deepEqual(plan.results[0].changes, expected)
  assert.equal(plan.results[0].needs_assessment, true)
  assert.match(
    discoverySummary(plan.results, 'baseline', 'glm-5.3-flash'),
    /latest 1\.0\.0 → 1\.2\.0/,
  )
  let promptContext
  let evidencePlan
  await runWatch({
    ...context,
    discoveryPath,
    output: join(assessmentsDir, 'upstream-watch-assessment-codex'),
    observe: async () => assert.fail('Do not query again'),
    evidence: async (data) => {
      evidencePlan = data
      return { scope: 'fixture' }
    },
    execute: async (prompt) => {
      promptContext = JSON.parse(prompt.split('本轮上下文\n\n')[1])
      return report()
    },
  })
  assert.equal(evidencePlan.reviewed, null)
  assert.deepEqual(evidencePlan.changes, expected)
  assert.equal(promptContext.review_from_baseline, true)
  assert.equal(promptContext.previous_observation, null)
  assert.deepEqual(promptContext.version_changes, expected)
  const result = collectAssessments({
    ...context,
    discoveryPath,
    assessmentsDir,
  })
  assert.equal(result.failed, 0)
  assert.equal(result.mail_required, true)
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /项目适配版本审查/,
  )
  assert.equal(readFileSync(statePath, 'utf8'), saved)
  current.channels.latest = '1.2.1'
  const next = await runWatch({ ...context, discover: true })
  assert.deepEqual(next.results[0].changes, [
    { channel: 'latest', from: '1.2.0', to: '1.2.1' },
  ])
})

test('manual baseline review forces an unchanged CLI and reports failures without scheduling retries', async (t) => {
  const context = fixture(t)
  const options = {
    ...context,
    fromBaseline: true,
    observe: async () => ({
      ...observation,
      channels: { latest: '1.0.0', alpha: '1.0.0' },
    }),
  }
  const result = await runWatch({
    ...options,
    execute: async () => report('no_action'),
  })
  assert.equal(result.mail_required, true)
  assert.deepEqual(result.results[0].changes, [])
  const failed = await runWatch({
    ...options,
    execute: async () => {
      throw new Error('fixture failure')
    },
  })
  assert.equal(failed.failed, 1)
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /请手动重新运行/,
  )
  assert(!existsSync(join(context.output, 'state.json')))
})

test('a no-action update sends a short notice once and keeps the full report', async (t) => {
  const context = fixture(t)
  const current = structuredClone(observation)
  const options = {
    ...context,
    observe: async () => structuredClone(current),
    execute: t.mock.fn(async () => report('no_action')),
  }
  assert.equal((await runWatch(options)).mail_required, true)
  acknowledgeMail(context.output)
  current.channels = { latest: '1.1.0', alpha: '1.2.0-alpha.1' }
  assert.equal((await runWatch(options)).mail_required, true)
  const mail = readFileSync(join(context.output, 'mail.md'), 'utf8')
  assert(
    mail.includes(
      '## Codex\n\n版本更新 latest 1.0.0 → 1.1.0，alpha 1.1.0-alpha.1 → 1.2.0-alpha.1',
    ),
  )
  assert.match(mail, /源码审查未发现需要修改 Pivor 的地方/)
  assert.doesNotMatch(mail, /查阅依据/)
  assert.match(
    readFileSync(join(context.output, 'codex-report.md'), 'utf8'),
    /查阅依据/,
  )
  const retry = await runWatch(options)
  assert.equal(retry.mail_required, true)
  assert.equal(readFileSync(join(context.output, 'mail.md'), 'utf8'), mail)
  acknowledgeMail(context.output)
  assert.equal((await runWatch(options)).mail_required, false)
  assert.equal(options.execute.mock.callCount(), 2)
  assert.equal(
    (await runWatch({ ...options, force: true })).mail_required,
    false,
  )
})

test('source-only updates do not imply a published latest version', async (t) => {
  const context = fixture(t)
  await runWatch({
    ...context,
    observe: async () => ({
      kind: 'source_revision',
      url: observation.url,
      version: '1.1.0',
    }),
    execute: async () => report('no_action'),
  })
  const mail = readFileSync(join(context.output, 'mail.md'), 'utf8')
  assert(mail.includes('源码版本变化 1.0.0 → 1.1.0'))
  assert.doesNotMatch(mail, /latest/)
})

test('undelivered mail retries without rerunning analysis and acknowledgement deduplicates delivery', async (t) => {
  const context = fixture(t)
  const current = structuredClone(observation)
  context.observe = async () => structuredClone(current)
  let calls = 0
  const execute = async () => {
    calls += 1
    return report()
  }
  assert.equal((await runWatch({ ...context, execute })).mail_required, true)
  assert.equal((await runWatch({ ...context, execute })).mail_required, true)
  assert.equal(calls, 1)
  acknowledgeMail(context.output)
  assert.equal((await runWatch({ ...context, execute })).mail_required, false)
  assert.equal(calls, 1)
  assert.equal(loadState(join(context.output, 'state.json')).pending.length, 0)
  writeFileSync(
    join(context.root, `${source.adapter}/mod.rs`),
    'fn main() { let _changed = true; }\n',
  )
  assert.equal((await runWatch({ ...context, execute })).mail_required, false)
  assert.equal(calls, 1)
  assert.equal(
    (await runWatch({ ...context, execute, force: true })).mail_required,
    true,
  )
  assert.equal(calls, 2)
  current.channels.alpha = '1.2.0-alpha.1'
  assert.equal((await runWatch({ ...context, execute })).mail_required, true)
  assert.equal(calls, 3)
})

test('failed and incomplete assessments retry and cannot suppress a later impact report', async (t) => {
  const context = fixture(t)
  const failed = await runWatch({
    ...context,
    execute: async () => {
      throw new Error('provider unavailable')
    },
  })
  assert.equal(failed.failed, 1)
  assert.equal(failed.mail_required, true)
  assert.deepEqual(loadState(join(context.output, 'state.json')).entries, {})
  acknowledgeMail(context.output)
  const repeated = await runWatch({
    ...context,
    execute: async () => {
      throw new Error('provider unavailable')
    },
  })
  assert.equal(repeated.mail_required, true)
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /已暂停自动重试/,
  )
  acknowledgeMail(context.output)
  const paused = await runWatch({
    ...context,
    execute: async () => assert.fail('no third attempt'),
  })
  assert.equal(paused.results[0].status, 'retry_paused')
  assert.equal(paused.mail_required, false)
  assert.equal(
    (await runWatch({ ...context, force: true, execute: async () => report() }))
      .mail_required,
    true,
  )
  acknowledgeMail(context.output)
  const recurrence = await runWatch({
    ...context,
    force: true,
    execute: async () => {
      throw new Error('provider unavailable')
    },
  })
  assert.equal(recurrence.mail_required, true)
  const recovered = await runWatch({
    ...context,
    execute: async () => report('no_action'),
  })
  assert.equal(recovered.failed, 0)
  assert.equal(recovered.mail_required, false)
})

test('staged retries stop after two attempts across failure and incomplete, and reset on a new version', async (t) => {
  const context = fixture(t)
  const current = structuredClone(observation)
  context.observe = async () => structuredClone(current)
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  const output = join(assessmentsDir, 'upstream-watch-assessment-codex')
  const usage = {
    steps: 2,
    measured: 1,
    total: 300,
    input: 100,
    output: 50,
    cache_read: 150,
    cache_write: 0,
    tools: 1,
  }
  for (const attempt of [1, 2]) {
    await runWatch({ ...context, discover: true })
    await runWatch({
      ...context,
      output,
      discoveryPath,
      execute: async (prompt, options) => {
        if (attempt === 2) {
          const data = JSON.parse(prompt.split('本轮上下文\n\n')[1])
          assert.equal(data.previous_failure, 'failed')
        }
        options.onUsage(usage)
        if (attempt === 1) throw new Error('failed')
        return report('incomplete')
      },
    })
    const collected = collectAssessments({
      ...context,
      discoveryPath,
      assessmentsDir,
    })
    assert.deepEqual(collected.results[0].usage, usage)
    assert.equal(
      loadState(join(context.output, 'state.json')).attempts.codex.count,
      attempt,
    )
  }
  const plan = await runWatch({ ...context, discover: true })
  assert.equal(plan.results[0].needs_assessment, false)
  const collected = collectAssessments({
    ...context,
    discoveryPath,
    assessmentsDir,
  })
  assert.equal(collected.results[0].status, 'retry_paused')
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /已暂停自动重试/,
  )
  assert.equal(
    loadState(join(context.output, 'state.json')).entries.codex
      .reviewed_observation,
    null,
  )
  current.channels.alpha = '1.2.0-alpha.1'
  const result = await runWatch({ ...context, execute: async () => report() })
  assert.equal(result.results[0].report.assessment, 'action_required')
  assert.deepEqual(loadState(join(context.output, 'state.json')).attempts, {})
})

test('parallel assessments stay bounded, persist independently and retry only the failed CLI', async (t) => {
  const ids = ['codex', 'alpha', 'beta', 'gamma', 'delta', 'epsilon']
  const sources = ids.map((id) => ({
    ...source,
    id,
    name: id,
    adapter: `crates/service/src/adapters/${id}`,
  }))
  const context = fixture(t, sources)
  const gates = new Map()
  const started = []
  const queried = new Set()
  let active = 0
  let peak = 0
  const execution = runWatch({
    ...context,
    observe: async (item) => {
      queried.add(item.id)
      return structuredClone(observation)
    },
    execute: async (prompt) => {
      assert.equal(queried.size, ids.length)
      const { cli_id: id } = JSON.parse(prompt.split('本轮上下文\n\n')[1])
      started.push(id)
      active += 1
      peak = Math.max(peak, active)
      try {
        return await new Promise((resolve, reject) => {
          gates.set(id, { resolve, reject })
        })
      } finally {
        active -= 1
      }
    },
  })
  await new Promise(setImmediate)
  assert.deepEqual(started, ids.slice(0, 3))
  gates.get('alpha').resolve(report('no_action'))
  await new Promise(setImmediate)
  assert.equal(started.length, 4)
  assert.deepEqual(
    Object.keys(loadState(join(context.output, 'state.json')).entries),
    ['alpha'],
  )
  assert.deepEqual(
    JSON.parse(readFileSync(join(context.output, 'results.json'), 'utf8')).map(
      (item) => item.cli_id,
    ),
    ['alpha'],
  )
  gates.get('beta').reject(new Error('fixture provider failure'))
  await new Promise(setImmediate)
  assert.equal(started.length, 5)
  for (const id of ['codex', 'gamma', 'delta'])
    gates.get(id).resolve(report('no_action'))
  await new Promise(setImmediate)
  gates.get('epsilon').resolve(report('no_action'))
  const result = await execution
  assert.equal(peak, 3)
  assert.equal(queried.size, ids.length)
  assert.equal(active, 0)
  assert.equal(result.failed, 1)
  assert.equal(result.mail_required, true)
  assert.deepEqual(
    result.results.map((item) => item.cli_id),
    ids,
  )
  const state = loadState(join(context.output, 'state.json'))
  assert.equal(Object.keys(state.entries).length, 5)
  assert.deepEqual(Object.keys(state.failures), ['beta'])
  acknowledgeMail(context.output)
  const retried = []
  const recovered = await runWatch({
    ...context,
    execute: async (prompt) => {
      const { cli_id: id } = JSON.parse(prompt.split('本轮上下文\n\n')[1])
      retried.push(id)
      return report('no_action')
    },
  })
  assert.deepEqual(retried, ['beta'])
  assert.equal(recovered.failed, 0)
  assert.equal(recovered.mail_required, true)
  assert.deepEqual(
    loadState(join(context.output, 'state.json')).pending.map(
      (item) => item.cli_id,
    ),
    ['beta'],
  )
  assert.deepEqual(loadState(join(context.output, 'state.json')).failures, {})
})

test('workers reuse discovery, emit only results and leave all state and delivery to collection', async (t) => {
  const ids = ['codex', 'alpha', 'beta']
  const sources = ids.map((id) => ({
    ...source,
    id,
    name: id,
    adapter: `crates/service/src/adapters/${id}`,
  }))
  const context = fixture(t, sources)
  const unchanged = {
    ...observation,
    channels: { latest: '1.0.0', alpha: '1.0.0' },
  }
  let queries = 0
  const observe = async (item) => {
    queries += 1
    return structuredClone(item.id === 'beta' ? unchanged : observation)
  }
  await runWatch({
    ...context,
    agent: 'beta',
    force: true,
    observe,
    execute: async () => report('no_action'),
  })
  queries = 0
  const plan = await runWatch({ ...context, discover: true, observe })
  assert.deepEqual(
    plan.results
      .filter((item) => item.needs_assessment)
      .map((item) => item.cli_id),
    ['codex', 'alpha'],
  )
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  await Promise.all(
    ['codex', 'alpha'].map(async (id) => {
      const output = join(assessmentsDir, `upstream-watch-assessment-${id}`)
      await runWatch({
        ...context,
        output,
        agent: id,
        discoveryPath,
        observe: async () =>
          assert.fail('Assessment must not query versions again'),
        execute: async () =>
          report(id === 'codex' ? 'action_required' : 'no_action'),
      })
      assert.deepEqual(readdirSync(output), ['results.json'])
    }),
  )
  assert.equal(queries, 3)
  assert.deepEqual(
    Object.keys(loadState(join(context.output, 'state.json')).entries),
    ['beta'],
  )
  const collected = collectAssessments({
    ...context,
    discoveryPath,
    assessmentsDir,
  })
  assert.equal(collected.failed, 0)
  assert.equal(collected.mail_required, true)
  const state = loadState(join(context.output, 'state.json'))
  assert.deepEqual(Object.keys(state.entries).sort(), ids.slice().sort())
  assert.deepEqual(
    state.pending.map((item) => item.cli_id),
    ['codex', 'alpha'],
  )
  const [full, brief] = readFileSync(
    join(context.output, 'mail.md'),
    'utf8',
  ).split('─'.repeat(64))
  assert.match(full, /## codex\n\n版本更新 alpha 1\.0\.0 → 1\.1\.0-alpha\.1/)
  assert.match(full, /续接行为需要调整/)
  assert.match(brief, /## alpha\n\n版本更新 alpha 1\.0\.0 → 1\.1\.0-alpha\.1/)
  assert.doesNotMatch(brief, /查阅依据/)
  assert(existsSync(join(context.output, 'codex-report.md')))
  assert(existsSync(join(context.output, 'alpha-report.md')))
  acknowledgeMail(context.output)
  const next = await runWatch({ ...context, discover: true, observe })
  assert(next.results.every((item) => !item.needs_assessment))
})

test('collection rejects a result from a different version and keeps the reviewed version intact', async (t) => {
  const context = fixture(t)
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  const output = join(assessmentsDir, 'upstream-watch-assessment-codex')
  await runWatch({ ...context, discover: true })
  await runWatch({
    ...context,
    discoveryPath,
    output,
    execute: async () => report(),
  })
  await runWatch({
    ...context,
    discover: true,
    observe: async () => ({
      ...observation,
      channels: { ...observation.channels, latest: '1.2.0' },
    }),
  })
  const result = collectAssessments({
    ...context,
    discoveryPath,
    assessmentsDir,
  })
  assert.equal(result.failed, 1)
  assert.match(result.results[0].message, /does not match discovery/)
  assert.deepEqual(loadState(join(context.output, 'state.json')).entries, {})
  assert(!existsSync(join(context.output, 'codex-report.md')))
})

test('a pending email survives a later plan with no work, without invoking a worker', async (t) => {
  const context = fixture(t)
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  await runWatch({ ...context, execute: async () => report() })
  for (const pending of [true, false]) {
    const plan = await runWatch({ ...context, discover: true })
    assert.equal(plan.results[0].needs_assessment, false)
    const result = collectAssessments({
      ...context,
      discoveryPath,
      assessmentsDir,
    })
    assert.equal(result.mail_required, pending)
    assert.equal(result.failed, 0)
    if (pending) acknowledgeMail(context.output)
  }
})

test('collection reports missing and failed jobs without advancing assessed versions', async (t) => {
  const sources = ['codex', 'alpha'].map((id) => ({
    ...source,
    id,
    name: id,
    adapter: `crates/service/src/adapters/${id}`,
  }))
  const context = fixture(t, sources)
  await runWatch({ ...context, discover: true })
  const discoveryPath = join(context.output, 'results.json')
  const assessmentsDir = join(context.output, 'assessments')
  await runWatch({
    ...context,
    output: join(assessmentsDir, 'upstream-watch-assessment-codex'),
    agent: 'codex',
    discoveryPath,
    observe: async () =>
      assert.fail('Assessment must not query versions again'),
    execute: async () => {
      throw new Error('fixture provider failure')
    },
  })
  const collected = collectAssessments({
    ...context,
    discoveryPath,
    assessmentsDir,
  })
  assert.equal(collected.failed, 2)
  assert.equal(collected.mail_required, true)
  const state = loadState(join(context.output, 'state.json'))
  assert.deepEqual(state.entries, {})
  assert.deepEqual(Object.keys(state.failures).sort(), ['alpha', 'codex'])
  assert.match(state.failures.codex.message, /fixture provider failure/)
  assert.match(state.failures.alpha.message, /未生成评估结果/)
  assert.match(
    readFileSync(join(context.output, 'mail.md'), 'utf8'),
    /巡检失败 alpha\n\n版本更新 alpha 1\.0\.0 → 1\.1\.0-alpha\.1/,
  )
  const next = await runWatch({ ...context, discover: true })
  assert(next.results.every((item) => item.needs_assessment))
})

test('bad state fails closed and a retracted finding clears matching undelivered mail', async (t) => {
  const context = fixture(t)
  await runWatch({ ...context, execute: async () => report() })
  const clean = await runWatch({
    ...context,
    force: true,
    execute: async () => report('no_action'),
  })
  assert.equal(clean.mail_required, false)
  writeFileSync(join(context.output, 'state.json'), '{broken')
  await assert.rejects(
    runWatch({
      ...context,
      execute: async () => assert.fail('Model must not run'),
    }),
  )
  assert.equal(
    readFileSync(join(context.output, 'state.json'), 'utf8'),
    '{broken',
  )
})
