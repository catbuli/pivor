import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

export const name = 'DeepSeek Harness'
export const executable = 'dsh'
export const version = '0.2.2-rc.5'
export const packageName = '@deepseek-ai/dsh'
export const key = 'DEEPSEEK_API_KEY'

export function command(harnessHome, model, apiKey) {
  const patch = join(harnessHome, 'watch.patch.yml')
  writeFileSync(
    patch,
    `- id: agent-default-model
  config:
    provider: deepseek-official
    model: ${JSON.stringify(model)}
- id: llm-deepseek
  config:
    retryPolicy:
      mode: normal
      maxRetries: 0
- id: tool-subagent
  disabled: true
- id: tool-subagent-fork
  disabled: true
`,
  )

  return {
    args: [
      '--profile',
      'headless',
      '--patch',
      patch,
      '--permission-mode',
      'read-only',
      '--approval-policy',
      'never',
      '--json',
      '-',
    ],

    env: {
      DEEPSEEK_API_KEY: apiKey,
      DSH_HOME: harnessHome,
      DSH_TELEMETRY_DISABLED: '1',
    },
  }
}

export function readAnswer({ first, last, hasError }) {
  assert(
    first?.type === 'session' && first.sessionId,
    'Harness did not start a session',
  )
  assert(!hasError, 'Harness returned an error event')
  assert(
    last?.type === 'final' && last.reason?.kind === 'completed',
    'Harness did not complete the task',
  )
  assert(last.sessionId === first.sessionId, 'Harness session IDs do not match')
  assert(typeof last.text === 'string', 'Missing Harness final.text')
  return last.text
}

export function handleEvent(event, output, usage, tools, log) {
  output.first ??= event
  output.last = event
  if (event.type === 'error') output.hasError = true
  trackUsage(event, usage)
  const message = harnessEventProgress(event, tools)
  if (message) log(message)
}

function trackUsage(event, usage) {
  if (event.type === 'tool_call') usage.tools += 1
  if (event.type !== 'status') return
  if (event.phase === 'step_start') usage.steps += 1
  if (event.phase !== 'step_end') return
  const sample = event.usage
  if (!sample) return
  const {
    inputTokens,
    outputTokens,
    cacheReadTokens = 0,
    cacheWriteTokens = 0,
  } = sample
  if (
    ![inputTokens, outputTokens, cacheReadTokens, cacheWriteTokens].every(
      (value) => Number.isSafeInteger(value) && value >= 0,
    )
  )
    return
  usage.measured += 1
  usage.input += inputTokens
  usage.output += outputTokens
  usage.cache_read += cacheReadTokens
  usage.cache_write += cacheWriteTokens
  usage.total =
    usage.input + usage.output + usage.cache_read + usage.cache_write
}

function harnessEventProgress(event, tools) {
  if (!event || typeof event !== 'object') return
  if (event.type === 'session') return 'Harness 会话已创建'
  if (event.type === 'status') {
    const phases = {
      turn_start: '任务开始',
      step_start: '开始分析',
      turn_end: '任务结束',
    }
    const phase = Object.hasOwn(phases, event.phase)
      ? phases[event.phase]
      : null
    if (!phase) return
    const step = Number.isInteger(event.step) ? `，步骤 ${event.step}` : ''
    return `${phase}${step}`
  }
  if (event.type === 'tool_call') {
    const name =
      typeof event.tool === 'string' && /^[\w.:/-]{1,160}$/.test(event.tool)
        ? event.tool
        : '未知工具'
    tools.set(event.callId, name)
    const input =
      typeof event.input === 'string'
        ? event.input
        : JSON.stringify(event.input ?? {}, null, 2)
    return `调用工具 ${name}\n${input}`
  }
  if (event.type === 'tool_result') {
    const name = tools.get(event.callId) ?? '未知工具'
    tools.delete(event.callId)
    return [
      `工具 ${name} ${event.status === 'completed' ? '完成' : '失败'}`,
      event.result,
      event.error ? JSON.stringify(event.error, null, 2) : '',
    ]
      .filter(Boolean)
      .join('\n')
  }
  if (event.type === 'text') return event.text
  if (event.type === 'final') return 'Harness 已返回最终结果'
  if (event.type === 'error')
    return `Harness 报告执行错误：${event.message ?? event.code ?? '未知错误'}`
}
