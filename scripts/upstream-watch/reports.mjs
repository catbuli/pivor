import assert from 'node:assert/strict'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import remarkParse from 'remark-parse'
import { unified } from 'unified'
import { digest, redact, saveJson } from './shared.mjs'

export const maxAttempts = 2

function reportVerdict(markdown) {
  const lines = markdown.split(/\r?\n/)
  const { children } = unified().use(remarkParse).parse(markdown)
  const blocks = children.flatMap((node) =>
    node.type === 'list'
      ? node.children.flatMap((item) => item.children)
      : node,
  )
  let verdict
  for (const { type, position } of blocks) {
    if (type !== 'paragraph' && type !== 'heading') continue
    for (let i = position.start.line - 1; i < position.end.line; i += 1) {
      const line = lines[i]
        .replace(/^(?:#{1,6}|[-*])\s+/, '')
        .replaceAll('**', '')
        .trim()
      const match = line.match(
        /^评估结果\s*[:：]\s*(需要处理|无需修改|待核实)$/,
      )
      if (!match) continue
      if (!verdict && (i >= 5 || lines.slice(0, i).join('\n').length > 240))
        return
      if (verdict && verdict !== match[1]) return
      verdict = match[1]
    }
  }
  return verdict
}

export function markdownReport(answer) {
  assert(typeof answer === 'string' && answer.trim(), '模型没有返回报告正文')
  const markdown = redact(answer.trim())
  const verdict = reportVerdict(markdown)
  const assessment = {
    需要处理: 'action_required',
    无需修改: 'no_action',
    待核实: 'incomplete',
  }[verdict]
  if (assessment) return { assessment, markdown }
  return {
    assessment: 'incomplete',
    markdown: `评估结果：待核实\n\n${markdown}`,
  }
}

export function emptyState() {
  return {
    schema_version: 1,
    entries: {},
    attempts: {},
    pending: [],
    notified: {},
    failures: {},
  }
}

export function loadState(path) {
  if (!existsSync(path)) return emptyState()
  const state = JSON.parse(readFileSync(path, 'utf8'))
  assert(state.schema_version === 1, 'Unsupported upstream state version')
  state.attempts ??= {}
  for (const field of ['entries', 'notified', 'failures', 'attempts']) {
    assert(
      state[field] &&
        typeof state[field] === 'object' &&
        !Array.isArray(state[field]),
      `Invalid state.${field}`,
    )
  }
  assert(Array.isArray(state.pending), 'Invalid state.pending')
  for (const attempt of Object.values(state.attempts))
    assert(
      /^[a-f0-9]{64}$/.test(attempt.key) &&
        Number.isSafeInteger(attempt.count) &&
        attempt.count > 0,
      'Invalid attempt state',
    )
  for (const [id, entry] of Object.entries(state.entries)) {
    assert(
      /^[a-z]+$/.test(id) && /^[a-f0-9]{64}$/.test(entry.signature),
      'Invalid state entry',
    )
  }
  for (const item of state.pending) {
    assert(
      /^[a-f0-9]{64}$/.test(item.key) &&
        typeof (item.report?.markdown ?? item.report?.summary) === 'string' &&
        typeof item.name === 'string',
      'Invalid pending report',
    )
  }
  for (const item of Object.values(state.failures)) {
    assert(
      /^[a-f0-9]{64}$/.test(item.key) && typeof item.message === 'string',
      'Invalid failure state',
    )
  }
  return state
}

export function nextAttempt(state, id, observation) {
  const versions = observation.channels ?? observation.version
  const key = digest(
    observation.desktop?.cli ? [versions, observation.desktop.cli] : versions,
  )
  const previous = state.attempts[id]
  return { key, count: previous?.key === key ? previous.count + 1 : 1 }
}

function clearFailure(state, id) {
  const failure = state.failures[id]
  if (failure) delete state.notified[failure.key]
  delete state.failures[id]
}

function sectionHeading(title, { changes, observation }) {
  const heading = [`## ${title}`, desktopNote(observation)]
    .filter(Boolean)
    .join('\n\n')
  if (!changes?.length) return heading
  const versions = changes
    .map(({ channel, from, to }) => {
      const label =
        observation?.kind === 'source_revision' && channel === 'latest'
          ? '源码版本变化'
          : channel
      return `${label} ${from} → ${to}`
    })
    .join('，')
  return `${heading}\n\n${observation?.kind === 'source_revision' ? '' : '版本更新 '}${versions}`
}

export function desktopNote({ desktop } = {}) {
  if (!desktop) return ''
  const status =
    desktop.cli ?? (desktop.gap ? `未确认（${desktop.gap}）` : '版本未公开')
  const risk = desktop.risk ? ` · 更新说明提及 ${desktop.risk}` : ''
  return `macOS ${desktop.version ?? '版本未确认'} · 内置 CLI ${status}${risk}`
}

function reportMarkdown(item) {
  const report = item.report
  const observation = item.observation
  const observed = observation.channels
    ? Object.entries(observation.channels)
        .map(([channel, value]) => `${channel} ${value}`)
        .join('，')
    : observation.version
  return [
    sectionHeading(item.name, item),
    `Pivor 修订 ${item.pivor_revision}`,
    `适配参考版本 ${item.baseline}`,
    `上游观察 ${observed}${observation.kind === 'source_revision' ? '（源码版本，发布状态见评估）' : ''}`,
    `观察来源 ${observation.url}`,
    report.markdown ?? report.summary,
    ...(item.paused ? ['本版本已暂停自动重试，可手动强制评估。'] : []),
  ].join('\n\n')
}

export function prepareMail(state, output, fromBaseline = false) {
  const reports = state.pending.filter((item) => !state.notified[item.key])
  const failures = Object.values(state.failures).filter(
    (item) => !state.notified[item.key],
  )
  const receipt = { keys: [...reports, ...failures].map((item) => item.key) }
  saveJson(join(output, 'mail-receipt.json'), receipt)
  const sections = reports.map((item) =>
    item.report.assessment === 'no_action'
      ? `${sectionHeading(item.name, item)}\n\n源码审查未发现需要修改 Pivor 的地方。`
      : reportMarkdown(item),
  )
  for (const failure of failures)
    sections.push(
      [
        sectionHeading(`巡检失败 ${failure.name}`, failure),
        '',
        failure.message,
        '',
        fromBaseline
          ? '请手动重新运行项目适配版本审查。'
          : failure.paused
            ? '本版本已暂停自动重试，可手动强制评估。'
            : '本项等待下次重试。',
      ].join('\n'),
    )
  const separator = `\n\n${'─'.repeat(64)}\n\n`
  const title = fromBaseline ? '项目适配版本审查' : '巡检'
  writeFileSync(
    join(output, 'mail.md'),
    `# Pivor 上游 CLI ${title}\n\n${sections.join(separator)}\n`,
  )
  const subject = `Pivor CLI ${title}：${reports.length} 项评估，${failures.length} 项失败`
  writeFileSync(join(output, 'mail-subject.txt'), subject)
  return { mail_required: receipt.keys.length > 0, mail_subject: subject }
}

export function acknowledgeMail(output) {
  const path = join(output, 'state.json')
  assert(existsSync(path), 'No state to acknowledge')
  const state = loadState(path)
  const receipt = JSON.parse(
    readFileSync(join(output, 'mail-receipt.json'), 'utf8'),
  )
  assert(
    Array.isArray(receipt.keys) &&
      receipt.keys.every((key) => /^[a-f0-9]{64}$/.test(key)),
    'Invalid mail receipt',
  )
  const sent = new Set(receipt.keys)
  for (const key of sent) state.notified[key] = new Date().toISOString()
  state.pending = state.pending.filter((item) => !sent.has(item.key))
  saveJson(path, state)
}

function recordFailure(
  state,
  source,
  { message, usage },
  { changes, observation },
) {
  const paused = state.attempts[source.id]?.count >= maxAttempts
  const key = digest([source.id, message, paused, ...(changes ?? [])])
  if (state.failures[source.id]?.key !== key) clearFailure(state, source.id)
  state.failures[source.id] = {
    key,
    name: source.name,
    changes,
    observation: observation && { kind: observation.kind },
    message,
    paused,
  }
  return { cli_id: source.id, status: 'failed', message, usage }
}

export function applyResult(state, source, plan, result, output) {
  const { id, name } = source
  const { observation, baseline, changes } = plan
  if (observation?.desktop?.cli)
    (state.desktop ??= {})[id] = observation.desktop
  if (plan.status === 'retry_paused') return plan
  if (result.status === 'failed') {
    if (result.attempted)
      state.attempts[id] = nextAttempt(state, id, observation)
    return recordFailure(state, source, result, plan)
  }
  clearFailure(state, id)
  if (!plan.needs_assessment) {
    delete state.attempts[id]
    return plan
  }
  const { report, signature, usage, pivor_revision, assessed_at } = result
  const incomplete = report.assessment === 'incomplete'
  const attempt = nextAttempt(state, id, observation)
  const paused = incomplete && attempt.count >= maxAttempts
  const key = digest([
    id,
    signature,
    report.assessment,
    ...(paused ? ['paused'] : []),
  ])
  const item = {
    cli_id: id,
    name,
    observation,
    baseline,
    changes,
    model: result.model,
    report,
    signature,
    usage,
    pivor_revision,
    assessed_at,
    key,
    paused,
  }
  mkdirSync(output, { recursive: true })
  writeFileSync(join(output, `${id}-report.md`), `${reportMarkdown(item)}\n`)
  if (incomplete) state.attempts[id] = attempt
  else delete state.attempts[id]
  state.pending = state.pending.filter(
    (pending) => pending.cli_id !== id || pending.signature !== signature,
  )
  if (
    (plan.from_baseline ||
      changes.length ||
      report.assessment !== 'no_action') &&
    !state.notified[key]
  )
    state.pending.push(item)
  state.entries[id] = {
    signature,
    observation,
    reviewed_observation: incomplete ? plan.reviewed : observation,
    assessment: report.assessment,
    incomplete_report: incomplete ? report.markdown : undefined,
    assessed_at,
  }
  return item
}

export function readAssessment(assessmentsDir, source, plan) {
  const path = join(
    assessmentsDir,
    `upstream-watch-assessment-${source.id}`,
    'results.json',
  )
  try {
    assert(existsSync(path), `${source.name} 未生成评估结果，请查看对应 Job`)
    const rows = JSON.parse(readFileSync(path, 'utf8'))
    assert(
      Array.isArray(rows) && rows.length === 1 && rows[0].cli_id === source.id,
      'Unexpected assessment result',
    )
    const result = rows[0]
    assert.equal(
      result.plan_key,
      digest(plan),
      'Assessment does not match discovery',
    )
    if (result.status !== 'failed') {
      assert(
        /^[a-f0-9]{64}$/.test(result.signature),
        'Invalid assessment signature',
      )
      assert(
        typeof result.report?.markdown === 'string' &&
          result.report.markdown.trim(),
        'Missing Markdown report',
      )
    }
    return result
  } catch (error) {
    return { status: 'failed', message: error.message }
  }
}
