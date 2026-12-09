import assert from 'node:assert/strict'
import { join } from 'node:path'
import { redact } from './shared.mjs'

export const name = 'Claude Code'
export const executable = 'claude'
export const version = '2.1.311'
export const packageName = '@anthropic-ai/claude-code'
export const key = 'GLM_API_KEY'

const allowedTools = 'Read,Glob,Grep,WebFetch'

export function command(harnessHome, model, apiKey) {
  return {
    args: [
      '--print',
      '--restricted',
      '--strict-mcp-config',
      '--disable-slash-commands',
      '--no-session-persistence',
      '--model',
      model,
      '--permission-mode',
      'dontAsk',
      '--tools',
      allowedTools,
      '--allowedTools',
      allowedTools,
      '--output-format',
      'stream-json',
      '--verbose',
    ],

    env: {
      CLAUDE_CONFIG_DIR: join(harnessHome, '.claude'),
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1',
      ENABLE_TOOL_SEARCH: 'false',
      ANTHROPIC_BASE_URL: 'https://open.bigmodel.cn/api/anthropic',
      ANTHROPIC_AUTH_TOKEN: apiKey,
      ANTHROPIC_DEFAULT_HAIKU_MODEL: model,
      ANTHROPIC_DEFAULT_SONNET_MODEL: model,
      ANTHROPIC_DEFAULT_OPUS_MODEL: model,
      ANTHROPIC_DEFAULT_FABLE_MODEL: model,
    },
  }
}

export function readAnswer({ sessionId, result }) {
  assert(sessionId, 'Claude Code did not start a session')
  assert(result?.type === 'result', 'Claude Code did not return a result')
  assert.equal(
    result.session_id,
    sessionId,
    'Claude Code session IDs do not match',
  )
  if (result.subtype !== 'success' || result.is_error)
    throw new Error(
      redact(result.result || result.errors?.join('\n') || result.subtype),
    )
  assert(typeof result.result === 'string', 'Missing Claude Code response')
  return result.result
}

function trackResult(event, usage) {
  usage.steps = event.num_turns ?? usage.steps
  const {
    input_tokens,
    output_tokens,
    cache_read_input_tokens = 0,
    cache_creation_input_tokens = 0,
  } = event.usage ?? {}
  const counts = [
    input_tokens,
    output_tokens,
    cache_read_input_tokens,
    cache_creation_input_tokens,
  ]
  if (!counts.every((value) => Number.isSafeInteger(value) && value >= 0))
    return
  usage.measured = usage.steps
  usage.input = input_tokens
  usage.output = output_tokens
  usage.cache_read = cache_read_input_tokens
  usage.cache_write = cache_creation_input_tokens
  usage.total = counts.reduce((sum, count) => sum + count, 0)
}

export function handleEvent(event, output, usage, tools, log) {
  const { model } = output
  if (event.type === 'system' && event.subtype === 'init') {
    output.sessionId = event.session_id
    assert.equal(event.model, model, 'Unexpected Claude Code model')
    log(`Claude Code 会话已创建，模型 ${model}`)
  } else if (event.type === 'result') {
    output.result = event
    trackResult(event, usage)
  } else if (event.type === 'assistant' || event.type === 'user') {
    const { id, content } = event.message
    if (event.type === 'assistant' && id && id !== output.messageId) {
      output.messageId = id
      usage.steps += 1
    }
    if (!Array.isArray(content)) return
    for (const block of content) {
      if (block.type === 'tool_use') {
        usage.tools += 1
        tools.set(block.id, block.name)
        log(`调用工具 ${block.name}\n${JSON.stringify(block.input)}`)
      } else if (block.type === 'tool_result') {
        const name = tools.get(block.tool_use_id) ?? '未知工具'
        tools.delete(block.tool_use_id)
        const value =
          typeof block.content === 'string'
            ? block.content
            : JSON.stringify(block.content)
        log(`工具 ${name} ${block.is_error ? '失败' : '完成'}\n${value}`)
      } else if (event.type === 'assistant' && block.type === 'text') {
        log(block.text)
      }
    }
  }
}
