import assert from 'node:assert/strict'
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import {
  defaultModel as model,
  readHarnessAnswer,
  runHarness,
} from './harness.mjs'

const report = '评估结果：需要处理\n\n### 兼容性\n\n核对续接参数。'

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'pivor-harness-test-'))
  for (const [key, value] of Object.entries({
    GLM_API_KEY: 'upstream-test-placeholder-key',
    DEEPSEEK_API_KEY: 'deepseek-test-placeholder-key',
  })) {
    const previous = process.env[key]
    process.env[key] = value
    t.after(() => {
      if (previous === undefined) delete process.env[key]
      else process.env[key] = previous
    })
  }
  t.after(() => rmSync(root, { recursive: true, force: true }))
  return { root, onProgress: () => {} }
}

test('Harness validates completion and accepts long reports', () => {
  const result = {
    type: 'result',
    session_id: 'session-1',
    subtype: 'success',
    is_error: false,
    result: report,
  }
  const parse = () => readHarnessAnswer({ sessionId: 'session-1', result })
  assert.deepEqual(parse(), report)
  result.result = '核对完成。\n\n' + report + '\n\n' + 'x'.repeat(20000)
  assert.equal(parse(), result.result)
  result.is_error = true
  result.result = 'provider denied'
  assert.throws(parse, /provider denied/)
  result.is_error = false
  result.subtype = 'error_during_execution'
  result.result = report
  assert.throws(parse)
  result.session_id = 'other'
  assert.throws(parse, /do not match/)
  assert.throws(() => readHarnessAnswer({}))
})

test('a missing key never falls back to a different provider', (t) => {
  const context = fixture(t)
  delete process.env.GLM_API_KEY
  assert.throws(() => runHarness('inspect', context), /GLM_API_KEY/)
  process.env.GLM_API_KEY = 'upstream-test-placeholder-key'
  delete process.env.DEEPSEEK_API_KEY
  assert.throws(
    () => runHarness('inspect', { ...context, model: 'deepseek-flash' }),
    /DEEPSEEK_API_KEY/,
  )
  assert.throws(
    () => runHarness('inspect', { ...context, model: 'unknown' }),
    /Unknown review model/,
  )
})

test(
  'DeepSeek Harness uses its own key and read-only profile, tracks usage and validates completion',
  { skip: process.platform === 'win32' },
  async (t) => {
    const context = fixture(t)
    const executable = join(context.root, 'fake-dsh')
    writeFileSync(
      executable,
      `#!/usr/bin/env node
const arg = flag => process.argv[process.argv.indexOf(flag)+1]
const patch = require('node:fs').readFileSync(arg('--patch'),'utf8')
if (!patch.includes('model: "deepseek-flash"') || !patch.includes('maxRetries: 0') || patch.includes('maxTokens:')) process.exit(2)
if (arg('--profile') !== 'headless' || arg('--permission-mode') !== 'read-only' || arg('--approval-policy') !== 'never') process.exit(2)
if (process.env.DEEPSEEK_API_KEY !== 'deepseek-test-placeholder-key' || process.env.ANTHROPIC_AUTH_TOKEN || process.env.GLM_API_KEY || process.env.GITHUB_TOKEN) process.exit(2)
const send = event => console.log(JSON.stringify(event))
send({type:'session',sessionId:'fixture'})
send({type:'status',phase:'step_start',step:1})
send({type:'tool_call',callId:1,tool:'read',input:{path:'mod.rs'}})
send({type:'tool_result',callId:1,status:'completed',result:process.env.DEEPSEEK_API_KEY})
send({type:'status',phase:'step_end',usage:{inputTokens:10,outputTokens:5,cacheReadTokens:100}})
send({type:'final',sessionId:'fixture',reason:{kind:'completed'},text:${JSON.stringify(report)}})
`,
      { mode: 0o755 },
    )
    const messages = []
    let usage
    const model = 'deepseek-flash'
    const result = await runHarness('inspect', {
      ...context,
      model,
      executable,
      onProgress: (line) => messages.push(line),
      onUsage: (value) => {
        usage = value
      },
    })
    assert.deepEqual(result, report)
    assert.equal(usage.total, 115)
    assert.equal(usage.tools, 1)
    assert.match(messages.join('\n'), /调用工具 read/)
    assert(!messages.join('\n').includes(process.env.DEEPSEEK_API_KEY))
    const first = { type: 'session', sessionId: 'fixture' }
    assert.throws(
      () => readHarnessAnswer({ model, first, hasError: true }),
      /error event/,
    )
    assert.throws(() => readHarnessAnswer({ model, first }), /did not complete/)
  },
)

test(
  'long reviews finish after many tool rounds and large outputs while reporting usage',
  { skip: process.platform === 'win32' },
  async (t) => {
    const context = fixture(t)
    const executable = join(context.root, 'fake-long-claude')
    writeFileSync(
      executable,
      `#!/usr/bin/env node
const arg = flag => process.argv[process.argv.indexOf(flag)+1]
if (arg('--model') !== 'glm-5.3-flash' || arg('--permission-mode') !== 'dontAsk') process.exit(2)
if (arg('--tools') !== 'Read,Glob,Grep,WebFetch' || arg('--allowedTools') !== arg('--tools')) process.exit(2)
if (!process.argv.includes('--restricted') || !process.argv.includes('--strict-mcp-config')) process.exit(2)
if (process.argv.includes('--max-turns') || process.argv.includes('--max-budget-usd')) process.exit(2)
if (process.env.ANTHROPIC_BASE_URL !== 'https://open.bigmodel.cn/api/anthropic') process.exit(2)
if (process.env.ANTHROPIC_AUTH_TOKEN !== 'upstream-test-placeholder-key') process.exit(2)
if (process.env.GITHUB_TOKEN || process.env.GLM_API_KEY || process.env.DEEPSEEK_API_KEY || process.env.ANTHROPIC_API_KEY) process.exit(2)
for (const alias of ['HAIKU','SONNET','OPUS','FABLE']) {
  if (process.env['ANTHROPIC_DEFAULT_'+alias+'_MODEL'] !== arg('--model')) process.exit(2)
}
const send = event => console.log(JSON.stringify(event))
send({type:'system',subtype:'ui_invalidate'})
send({type:'system',subtype:'init',session_id:'fixture',model:arg('--model')})
for (let step = 1; step < 30; step += 1) {
  send({type:'assistant',message:{id:String(step),content:[{type:'tool_use',id:step,name:'Read'}]}})
  send({type:'user',message:{content:[{type:'tool_result',tool_use_id:step,content:'x'.repeat(150000)}]}})
}
send({type:'result',session_id:'fixture',subtype:'success',is_error:false,result:${JSON.stringify(report)},num_turns:30,usage:{
  input_tokens:6000,output_tokens:11610,cache_read_input_tokens:1500000,cache_creation_input_tokens:300
}})
`,
    )
    chmodSync(executable, 0o755)
    let usage
    const result = await runHarness('inspect', {
      ...context,
      executable,
      onUsage: (value) => {
        usage = value
      },
    })
    assert.deepEqual(result, report)
    assert.equal(usage.steps, 30)
    assert.equal(usage.measured, 30)
    assert.equal(usage.tools, 29)
    assert.equal(usage.cache_read, 1500000)
    assert.equal(usage.total, 50300 * 29 + 59210)
  },
)

test(
  'actual subprocess transport passes the task, enforces completion and times out',
  { skip: process.platform === 'win32' },
  async (t) => {
    const context = fixture(t)
    const executable = join(context.root, 'fake-claude')
    const events = [
      {
        type: 'system',
        subtype: 'init',
        model,
        session_id: 'session-1',
      },
      {
        type: 'assistant',
        message: {
          id: 'msg1',
          content: [
            { type: 'thinking', thinking: 'hidden reasoning' },
            {
              type: 'tool_use',
              id: 'call-1',
              name: 'WebFetch',
              input: {
                url: 'https://example.com/releases',
                secret: process.env.GLM_API_KEY,
              },
            },
            {
              type: 'tool_use',
              id: 'call-2',
              name: 'Glob',
              input: { pattern: 'crates/service/src/adapters/*' },
            },
          ],
        },
      },
      {
        type: 'user',
        message: {
          content: [
            {
              type: 'tool_result',
              tool_use_id: 'call-1',
              is_error: true,
              content: `HTTP 503\n${process.env.GLM_API_KEY}`,
            },
            {
              type: 'tool_result',
              tool_use_id: 'call-2',
              content: 'crates/service/src/adapters/codex/mod.rs',
            },
          ],
        },
      },
      {
        type: 'assistant',
        message: {
          id: 'msg2',
          content: [{ type: 'text', text: '已读取适配器，正在核对参数变化。' }],
        },
      },
      {
        type: 'result',
        session_id: 'session-1',
        subtype: 'success',
        result: report,
        num_turns: 2,
      },
    ]
    const stream = `${events.map((event) => JSON.stringify(event)).join('\n')}\n`
    writeFileSync(
      executable,
      `#!/usr/bin/env node\nlet task = ''\nfor await (const chunk of process.stdin) task += chunk\nif (!process.argv.includes('stream-json') || task !== 'inspect') process.exit(2)\nconst stream = ${JSON.stringify(stream)}\nprocess.stdout.write(stream.slice(0, 15))\nprocess.stderr.write('provider notice ' + process.env.ANTHROPIC_AUTH_TOKEN.slice(0, 10))\nsetTimeout(() => {\nprocess.stdout.write(stream.slice(15))\nprocess.stderr.write(process.env.ANTHROPIC_AUTH_TOKEN.slice(10) + '\\n')\n}, 10)\n`,
    )
    chmodSync(executable, 0o755)
    const activity = []
    assert.equal(
      await runHarness('inspect', {
        ...context,
        executable,
        onProgress: (message) => activity.push(message),
      }),
      report,
    )
    assert(activity.some((message) => message.includes('调用工具 WebFetch')))
    assert(activity.some((message) => message.includes('工具 WebFetch 失败')))
    assert(
      activity.some((message) =>
        message.includes('https://example.com/releases'),
      ),
    )
    assert(activity.some((message) => message.includes('HTTP 503')))
    assert(
      activity.some((message) =>
        message.includes('crates/service/src/adapters/*'),
      ),
    )
    assert(
      activity.some((message) =>
        message.includes('crates/service/src/adapters/codex/mod.rs'),
      ),
    )
    assert(activity.some((message) => message.includes('已读取适配器')))
    assert(activity.some((message) => message.includes('部分用量缺失')))
    assert(
      activity.some((message) =>
        message.includes('provider notice [redacted]'),
      ),
    )
    assert(!activity.join('\n').includes('hidden reasoning'))
    assert(!activity.join('\n').includes(process.env.GLM_API_KEY))
    writeFileSync(
      executable,
      `#!/usr/bin/env node\nconsole.log(JSON.stringify({ type: "system", subtype: "init", session_id: "session-1", model: "${model}", privateValue: process.env.ANTHROPIC_AUTH_TOKEN }))\nsetInterval(() => {}, 1000)\n`,
    )
    const progress = []
    await assert.rejects(
      runHarness('inspect', {
        ...context,
        executable,
        timeoutMs: 250,
        progressIntervalMs: 20,
        onProgress: (message) => progress.push(message),
      }),
      /exceeded/,
    )
    assert(progress.some((message) => message.includes('仍在运行')))
    assert(progress.some((message) => message.includes('会话已创建')))
    assert(!progress.join('\n').includes(process.env.GLM_API_KEY))
    const count = progress.length
    await new Promise((done) => setTimeout(done, 60))
    assert.equal(progress.length, count)
  },
)
