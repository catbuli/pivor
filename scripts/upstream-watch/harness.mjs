import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { redact } from './shared.mjs'
import * as claude from './claude.mjs'
import * as deepseek from './deepseek.mjs'

export const defaultModel = 'glm-5.3-flash'

export function harnessFor(model) {
  if (model === defaultModel || model === 'glm-5.3') return claude
  if (model === 'deepseek-flash') return deepseek
  throw new Error(`Unknown review model: ${model}`)
}

export function prepareHarness({
  model = defaultModel,
  executable,
  installHarness,
  onProgress,
}) {
  const harness = harnessFor(model)
  const { name, packageName, version } = harness
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !/(KEY|TOKEN|PASSWORD|MAIL_CONNECTION)/.test(name),
    ),
  )
  if (installHarness) {
    onProgress(`准备 ${name} ${version}`)
    execFileSync('npm', ['install', '--global', `${packageName}@${version}`], {
      stdio: 'inherit',
      timeout: 120000,
      env,
    })
  }
  const installed = execFileSync(
    executable ?? harness.executable,
    ['--version'],
    {
      encoding: 'utf8',
      timeout: 15000,
      env,
    },
  ).trim()
  assert.equal(
    installed,
    harness === claude ? `${version} (Claude Code)` : version,
    `Unexpected ${name} version: ${installed}`,
  )
}

export function readHarnessAnswer(output) {
  return harnessFor(output.model ?? defaultModel).readAnswer(output)
}

export function usageSummary(usage) {
  const partial = usage.measured !== usage.steps ? '（部分用量缺失）' : ''
  return `${usage.steps} 轮，工具 ${usage.tools} 次，累计 ${usage.total} Token${partial}，未缓存输入 ${usage.input}，缓存读取 ${usage.cache_read}，缓存写入 ${usage.cache_write}，输出 ${usage.output}`
}

export function runHarness(
  prompt,
  {
    model = defaultModel,
    executable,
    root,
    timeoutMs,
    onProgress = () => {},
    progressIntervalMs = 30000,
    onUsage = () => {},
  } = {},
) {
  const harness = harnessFor(model)
  const apiKey = process.env[harness.key]?.trim()
  assert(apiKey, `${harness.key} is required`)
  const harnessHome = mkdtempSync(
    join(tmpdir(), `pivor-upstream-${harness.executable}-`),
  )
  const command = harness.command(harnessHome, model, apiKey)
  const names = [
    'PATH SystemRoot TMPDIR TEMP TMP',
    'HTTPS_PROXY HTTP_PROXY ALL_PROXY NO_PROXY https_proxy http_proxy all_proxy no_proxy',
    'NODE_EXTRA_CA_CERTS SSL_CERT_FILE SSL_CERT_DIR',
  ]
    .join(' ')
    .split(' ')
  const environment = Object.fromEntries(
    Object.entries(process.env).filter(([key]) => names.includes(key)),
  )
  return new Promise((resolveRun, rejectRun) => {
    const child = spawn(executable ?? harness.executable, command.args, {
      cwd: root,
      env: {
        ...environment,
        HOME: harnessHome,
        USERPROFILE: harnessHome,
        ...command.env,
        NO_COLOR: '1',
      },
      detached: process.platform !== 'win32',
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    const output = { count: 0, model }
    let stderr = ''
    let failure
    let killTimer
    let lastOutputAt
    const usage = {
      steps: 0,
      measured: 0,
      tools: 0,
      input: 0,
      output: 0,
      cache_read: 0,
      cache_write: 0,
      total: 0,
    }
    const tools = new Map()
    const emitProgress = (message) => {
      for (const line of redact(message).split(/\r?\n/)) onProgress(line)
    }
    const startedAt = Date.now()
    const progressTimer = setInterval(() => {
      const elapsed = Math.floor((Date.now() - startedAt) / 1000)
      const activity = lastOutputAt
        ? `最近输出在 ${Math.floor((Date.now() - lastOutputAt) / 1000)} 秒前`
        : `尚未收到 ${harness.name} 输出`
      onProgress(
        `仍在运行，已用 ${elapsed} 秒，收到 ${output.count} 条事件，${activity}`,
      )
    }, progressIntervalMs)
    progressTimer.unref()
    child.on('spawn', () => onProgress(`${harness.name} 进程已启动`))
    const kill = (signal) => {
      try {
        if (process.platform === 'win32') child.kill(signal)
        else if (child.pid) process.kill(-child.pid, signal)
      } catch (error) {
        if (error.code !== 'ESRCH') failure ??= error
      }
    }
    const stop = () => {
      kill('SIGTERM')
      killTimer ??= setTimeout(() => kill('SIGKILL'), 2000)
    }
    let timer
    if (timeoutMs) {
      timer = setTimeout(() => {
        failure = new Error(
          `${harness.name} exceeded ${timeoutMs / 1000} seconds`,
        )
        stop()
      }, timeoutMs)
    }
    const monitor = (stream) => {
      stream.on('data', () => {
        lastOutputAt = Date.now()
      })
      return createInterface({ input: stream, crlfDelay: Infinity })
    }
    monitor(child.stdout).on('line', (line) => {
      if (failure || !line.trim()) return
      try {
        const event = JSON.parse(line)
        output.count += 1
        harness.handleEvent(event, output, usage, tools, emitProgress)
        if (
          event.type === 'result' ||
          (event.type === 'status' && event.phase === 'step_end')
        )
          emitProgress(usageSummary(usage))
      } catch (error) {
        failure = error
        stop()
      }
    })
    monitor(child.stderr).on('line', (line) => {
      if (!line.trim()) return
      const safe = redact(line)
      stderr = `${stderr}${safe}\n`.slice(-16000)
      emitProgress(`${harness.name}：${safe}`)
    })
    child.stdin.on('error', (error) => {
      if (error.code !== 'EPIPE') failure ??= error
    })
    child.on('error', (error) => {
      failure = error
    })
    child.on('close', (code) => {
      clearTimeout(timer)
      clearTimeout(killTimer)
      clearInterval(progressTimer)
      onUsage(usage)
      if (process.platform !== 'win32') kill('SIGKILL')
      rmSync(harnessHome, { recursive: true, force: true })
      if (failure) rejectRun(failure)
      else if (code !== 0 && !output.result?.is_error)
        rejectRun(
          new Error(
            `${harness.name} exited with code ${code}: ${redact(stderr)}`,
          ),
        )
      else {
        try {
          resolveRun(readHarnessAnswer(output))
        } catch (error) {
          rejectRun(error)
        }
      }
    })
    child.stdin.end(prompt)
  })
}
