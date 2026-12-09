import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { digest, redact, repositoryFile, saveJson } from './shared.mjs'
import {
  adapterSource,
  discoverSource,
  loadSources,
  observeSource,
  readBaselines,
  upstreamEvidence,
} from './sources.mjs'
import {
  defaultModel,
  harnessFor,
  prepareHarness,
  runHarness,
  usageSummary,
} from './harness.mjs'
import {
  acknowledgeMail,
  applyResult,
  desktopNote,
  emptyState,
  loadState,
  markdownReport,
  prepareMail,
  readAssessment,
} from './reports.mjs'

const projectRoot = resolve(import.meta.dirname, '../..')

function logProgress(message) {
  console.error(
    `[upstream-watch ${new Date().toISOString()}] ${redact(message).replace(/[\r\n]/g, ' ')}`,
  )
}

function codeFingerprint(root, task) {
  const files = execFileSync(
    'git',
    ['ls-files', '-z', '--', 'crates/service/src', 'crates/core/src'],
    { cwd: root, encoding: 'utf8' },
  )
    .split('\0')
    .filter(Boolean)
  assert(files.length, 'No tracked Pivor source files found')
  return digest([
    task,
    ...files
      .sort()
      .map((path) => [path, readFileSync(repositoryFile(root, path), 'utf8')]),
  ])
}

function actionOutput(values) {
  if (!process.env.GITHUB_OUTPUT) return
  for (const [key, value] of Object.entries(values)) {
    assert(!String(value).includes('\n'), 'Invalid GitHub output')
    writeFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`, { flag: 'a' })
  }
}

function readDiscovery(path) {
  const results = JSON.parse(readFileSync(path, 'utf8'))
  assert(Array.isArray(results), 'Expected discovery results')
  const ids = new Set()
  for (const result of results) {
    assert(/^[a-z]+$/.test(result.cli_id), 'Invalid discovery CLI ID')
    assert(!ids.has(result.cli_id), 'Duplicate discovery CLI ID')
    ids.add(result.cli_id)
    assert(
      result.status === 'failed' ||
        (typeof result.needs_assessment === 'boolean' &&
          Array.isArray(result.changes) &&
          result.observation),
      'Invalid discovery result',
    )
  }
  return results
}

async function assess(source, plan, options) {
  const { root, model, timeoutMs, task, revision } = options
  const harness = harnessFor(model)
  const { observation, baseline } = plan
  const result = { cli_id: source.id, plan_key: digest(plan), model }
  const log = (message) => options.onProgress(`${source.name}：${message}`)
  const start = Date.now()
  try {
    const adapter = adapterSource(root, source)
    log(`已读取 ${adapter.path}，准备上游增量资料`)
    let upstream
    try {
      upstream = await options.evidence({ ...plan, source })
    } catch (error) {
      upstream = { gap: redact(error.message).slice(0, 500) }
    }
    log(upstream.gap ?? upstream.scope ?? upstream.url)
    const context = {
      cli_id: source.id,
      name: source.name,
      adapter: source.adapter,
      adapter_source: adapter,
      upstream_evidence: upstream,
      research_urls: source.research_urls,
      baseline_version: baseline,
      review_from_baseline: plan.from_baseline,
      previous_observation: plan.reviewed,
      previous_failure: plan.previous_failure,
      previous_incomplete_report: plan.previous_incomplete_report,
      observation: { ...observation, notes: undefined },
      version_changes: plan.changes,
      force_reassessment: plan.force,
      pivor_revision: revision,
    }
    const prompt = `${task}\n\n本轮上下文\n\n${JSON.stringify(context, null, 2)}\n`
    log(`开始源码审查，${harness.name} 调用 ${model}`)
    result.attempted = true
    const answer = await options.execute(prompt, {
      root,
      model,
      executable: options.executable,
      timeoutMs,
      onProgress: log,
      onUsage: (usage) => {
        result.usage = usage
      },
    })
    const report = markdownReport(answer)
    log(
      `评估完成 ${report.assessment}，用时 ${Math.floor((Date.now() - start) / 1000)} 秒`,
    )
    return {
      ...result,
      report,
      signature: digest({
        source,
        observation,
        baseline,
        fingerprint: options.fingerprint,
        model,
        harnessVersion: harness.version,
      }),
      pivor_revision: revision,
      assessed_at: new Date().toISOString(),
    }
  } catch (error) {
    const message = redact(error.message).slice(0, 16000)
    log(`评估失败，${message.slice(0, 1000)}`)
    return { ...result, status: 'failed', message }
  } finally {
    if (result.usage) log(usageSummary(result.usage))
  }
}

function finishRun(output, results, state, onProgress, fromBaseline = false) {
  const failed = results.filter((result) => result.status === 'failed').length
  saveJson(join(output, 'results.json'), results)
  if (state && !fromBaseline) saveJson(join(output, 'state.json'), state)
  if (state) actionOutput({ state_ready: !fromBaseline, reports_ready: true })
  const delivery = state
    ? prepareMail(state, output, fromBaseline)
    : { mail_required: false }
  actionOutput({ ...delivery, failed: failed > 0 })
  onProgress(
    `巡检结束，共 ${results.length} 家，失败 ${failed} 家${delivery.mail_required ? '，需要发送邮件' : ''}`,
  )
  return { results, failed, ...delivery }
}

export function collectAssessments({
  root = projectRoot,
  output,
  discoveryPath,
  assessmentsDir,
  onProgress = logProgress,
}) {
  const sources = loadSources(root)
  const plans = readDiscovery(discoveryPath)
  const fromBaseline = plans.some((plan) => plan.from_baseline)
  const state = fromBaseline
    ? emptyState()
    : loadState(join(output, 'state.json'))
  const results = plans.map((plan) => {
    const source = sources.find((source) => source.id === plan.cli_id)
    assert(source, `Unknown CLI: ${plan.cli_id}`)
    const result = plan.needs_assessment
      ? readAssessment(assessmentsDir, source, plan)
      : plan
    onProgress(
      `${source.name}：${result.message ?? result.status ?? result.report.assessment}`,
    )
    return applyResult(state, source, plan, result, output)
  })
  return finishRun(output, results, state, onProgress, fromBaseline)
}

export function discoverySummary(plans, mode, model) {
  const pending = plans.filter((plan) => plan.needs_assessment)
  const lines = [
    `### ${mode} · ${pending.length}/${plans.length} eligible for review`,
  ]
  if (mode === 'baseline')
    lines.push(
      'Forced review from README versions. Scheduled review history is unchanged.',
    )
  if (mode === 'discover')
    lines.push('Versions only. Select check to run a model review.')
  else if (pending.length)
    lines.push(
      `Queued for ${model} via ${harnessFor(model).name}: ${pending.map((plan) => plan.cli_id).join(', ')}.`,
    )
  else if (
    plans.every((plan) =>
      ['no_update', 'already_assessed'].includes(plan.status),
    )
  )
    lines.push(
      `Skipped ${model}. No version changes. To review an unchanged CLI, select it and enable force in check mode.`,
    )
  else
    lines.push(`Skipped ${model}. See lookup failures or paused retries below.`)
  for (const plan of plans) {
    const reason = {
      failed: 'Version lookup failed',
      retry_paused: 'Automatic retries paused',
      no_update: 'No version update',
      already_assessed: 'Unchanged since last review',
    }[plan.status]
    const range = plan.changes
      ?.map(({ channel, from, to }) => `${channel} ${from} → ${to}`)
      .join(', ')
    const current =
      plan.observation?.version ?? JSON.stringify(plan.observation?.channels)
    lines.push(
      [
        `- ${plan.cli_id} — ${reason || range || `Forced review at ${current}`}`,
        desktopNote(plan.observation),
      ]
        .filter(Boolean)
        .join(' · '),
    )
  }
  return lines.join('\n')
}

export async function runWatch({
  root = projectRoot,
  output = join(root, '.work/upstream-watch'),
  agent,
  model = defaultModel,
  force = false,
  fromBaseline = false,
  discover = false,
  discoveryPath,
  concurrency = 3,
  observe = observeSource,
  onProgress = logProgress,
  ...assessment
} = {}) {
  root = realpathSync(root)
  harnessFor(model)
  output = resolve(output)
  assert(
    Number.isInteger(concurrency) && concurrency >= 1 && concurrency <= 6,
    'Concurrency must be 1–6',
  )
  const sources = loadSources(root)
  const selected = sources.filter((source) => !agent || source.id === agent)
  assert(selected.length, `Unknown CLI: ${agent}`)
  const baselines = readBaselines(
    readFileSync(join(root, 'README.md'), 'utf8'),
    sources,
  )
  const statePath = join(output, 'state.json')
  const state = discoveryPath
    ? null
    : fromBaseline
      ? emptyState()
      : loadState(statePath)
  const cached = discoveryPath ? readDiscovery(discoveryPath) : null
  onProgress(
    cached ? '读取本轮版本查询结果' : `并行查询 ${selected.length} 家 CLI 版本`,
  )
  const plans = await Promise.all(
    selected.map(async (source) => {
      const baseline = baselines[source.id]
      if (!cached) {
        const plan = await discoverSource(source, baseline, state, {
          observe,
          force: force || fromBaseline,
          onProgress,
        })
        if (fromBaseline) plan.from_baseline = true
        return plan
      }
      const plan = cached.find((item) => item.cli_id === source.id)
      assert(plan, `Missing discovery result for ${source.id}`)
      assert.equal(plan.baseline, baseline, 'Discovery baseline changed')
      return plan
    }),
  )
  const queue = plans.flatMap((plan, index) =>
    plan.needs_assessment ? [index] : [],
  )
  onProgress(
    `需要模型评估 ${queue.length}/${plans.length} 家${discover ? '，版本查询完成' : ''}`,
  )
  if (discover) {
    const result = finishRun(output, plans, null, onProgress)
    actionOutput({
      assessment_agents: JSON.stringify(
        queue.map((index) => plans[index].cli_id),
      ),
      assessment_required: queue.length > 0,
      plan_ready: true,
    })
    return result
  }
  const results = new Array(plans.length)
  let completed = 0
  const finish = (index, result) => {
    results[index] = state
      ? applyResult(state, selected[index], plans[index], result, output)
      : result
    if (state && !fromBaseline) {
      saveJson(statePath, state)
      saveJson(join(output, 'results.json'), results.filter(Boolean))
    }
    completed += 1
    onProgress(`已完成 ${completed}/${plans.length} 家`)
  }
  for (const [index, plan] of plans.entries())
    if (!plan.needs_assessment) finish(index, plan)
  if (queue.length) {
    const task = readFileSync(
      join(root, 'scripts/upstream-watch/task.md'),
      'utf8',
    )
    const options = {
      model,
      execute: runHarness,
      evidence: upstreamEvidence,
      ...assessment,
      root,
      task,
      onProgress,
      fingerprint: codeFingerprint(root, task),
      revision: execFileSync('git', ['rev-parse', 'HEAD'], {
        cwd: root,
        encoding: 'utf8',
      }).trim(),
    }
    if (options.execute === runHarness) prepareHarness(options)
    const worker = async () => {
      while (queue.length) {
        const index = queue.shift()
        finish(index, await assess(selected[index], plans[index], options))
      }
    }
    await Promise.all(
      Array.from({ length: Math.min(concurrency, queue.length) }, worker),
    )
  }
  const result = finishRun(output, results, state, onProgress, fromBaseline)
  if (cached) actionOutput({ result_ready: true })
  return result
}

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      output: {
        type: 'string',
        default: join(projectRoot, '.work/upstream-watch'),
      },
      agent: { type: 'string' },
      model: { type: 'string', default: defaultModel },
      force: { type: 'boolean', default: false },
      'from-baseline': { type: 'boolean', default: false },
      'timeout-seconds': { type: 'string' },
      concurrency: { type: 'string', default: '3' },
      'install-harness': { type: 'boolean', default: false },
      discovery: { type: 'string' },
      assessments: { type: 'string' },
    },
  })
  const mode = positionals[0] ?? 'check'
  assert(
    positionals.length <= 1 &&
      ['check', 'discover', 'collect', 'acknowledge'].includes(mode),
    'Use check, discover, collect or acknowledge',
  )
  if (mode === 'acknowledge') return acknowledgeMail(resolve(values.output))
  if (mode === 'collect') {
    assert(
      values.discovery && values.assessments,
      'collect requires --discovery and --assessments',
    )
    const result = collectAssessments({
      output: resolve(values.output),
      discoveryPath: resolve(values.discovery),
      assessmentsDir: resolve(values.assessments),
    })
    if (result.failed) process.exitCode = 1
    return
  }
  let timeoutMs
  if (values['timeout-seconds'] !== undefined) {
    const seconds = Number(values['timeout-seconds'])
    assert(
      Number.isInteger(seconds) && seconds >= 1 && seconds <= 1800,
      'Timeout must be 1–1800 seconds',
    )
    timeoutMs = seconds * 1000
  }
  const result = await runWatch({
    output: values.output,
    agent: values.agent === 'all' ? undefined : values.agent,
    model: values.model,
    force: values.force,
    fromBaseline: values['from-baseline'],
    timeoutMs,
    concurrency: Number(values.concurrency),
    installHarness: values['install-harness'],
    discover: mode === 'discover',
    discoveryPath: values.discovery && resolve(values.discovery),
  })
  if (process.env.GITHUB_STEP_SUMMARY) {
    if (mode === 'discover')
      writeFileSync(
        process.env.GITHUB_STEP_SUMMARY,
        discoverySummary(
          result.results,
          values['from-baseline']
            ? 'baseline'
            : (process.env.WATCH_MODE ?? mode),
          values.model,
        ) + '\n',
        { flag: 'a' },
      )
    for (const item of result.results) {
      if (!item.usage) continue
      writeFileSync(
        process.env.GITHUB_STEP_SUMMARY,
        `- ${item.name ?? item.cli_id} · ${values.model}：${usageSummary(item.usage)}\n`,
        { flag: 'a' },
      )
    }
  }
  const { results, ...summary } = result
  console.log(
    JSON.stringify({
      output: resolve(values.output),
      evaluated: results.length,
      ...summary,
    }),
  )
  if (result.failed) process.exitCode = 1
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  main().catch((error) => {
    console.error(redact(error.message))
    process.exitCode = 1
  })
}
