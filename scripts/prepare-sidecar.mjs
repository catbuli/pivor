import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, mkdirSync } from 'node:fs'
import { resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { desktopDirectory, projectRoot as root } from './paths.mjs'

const { values } = parseArgs({
  options: { debug: { type: 'boolean' }, target: { type: 'string' } },
})
const debug = values.debug ?? process.env.TAURI_ENV_DEBUG === 'true'
const target =
  values.target ??
  process.env.TAURI_ENV_TARGET_TRIPLE ??
  process.env.CARGO_BUILD_TARGET ??
  execFileSync('rustc', ['-vV'], { cwd: root, encoding: 'utf8' })
    .split('\n')
    .find((line) => line.startsWith('host: '))
    ?.slice('host: '.length)
    .trim()
if (!target) throw new Error('Could not determine the Rust target')
const targets = execFileSync('rustc', ['--print', 'target-list'], {
  cwd: root,
  encoding: 'utf8',
})
  .split('\n')
  .map((line) => line.trim())
if (!targets.includes(target))
  throw new Error(`Unsupported Rust target: ${target}`)

const output = execFileSync(
  'cargo',
  [
    'build',
    ...(debug ? [] : ['--release']),
    '--target',
    target,
    '-p',
    'pivor-cli',
    '--bin',
    'pivor',
    '--locked',
    '--message-format=json-render-diagnostics',
  ],
  {
    cwd: root,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    maxBuffer: 16 * 1024 * 1024,
  },
)
const artifact = output
  .split('\n')
  .filter(Boolean)
  .map((line) => JSON.parse(line))
  .findLast(
    (message) =>
      message.reason === 'compiler-artifact' &&
      message.target.name === 'pivor' &&
      message.executable,
  )
if (!artifact) throw new Error('Cargo did not produce the Pivor CLI executable')
const windows = target.split('-').includes('windows')
const suffix = windows ? '.exe' : ''
const directory = resolve(desktopDirectory, 'src-tauri/binaries')
const destination = resolve(directory, `pivor-${target}${suffix}`)
mkdirSync(directory, { recursive: true })
copyFileSync(artifact.executable, destination)
if (process.platform !== 'win32') chmodSync(destination, 0o755)
