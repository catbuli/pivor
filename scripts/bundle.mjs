import { spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { desktopDirectory, tauriBundleConfig } from './paths.mjs'

const require = createRequire(import.meta.url)
const tauri = require.resolve('@tauri-apps/cli/tauri.js', {
  paths: [desktopDirectory],
})

const pubkey = process.env.PIVOR_UPDATE_PUBKEY?.trim()
const overrideConfig = {
  bundle: {
    createUpdaterArtifacts: !!process.env.TAURI_SIGNING_PRIVATE_KEY?.trim(),
  },
  ...(pubkey ? { plugins: { updater: { pubkey } } } : {}),
}

const { error, status } = spawnSync(
  process.execPath,
  [
    tauri,
    'build',
    '--config',
    tauriBundleConfig,
    ...process.argv.slice(2),
    '--config',
    JSON.stringify(overrideConfig),
  ],
  { cwd: desktopDirectory, stdio: 'inherit' },
)
if (error) throw error
process.exitCode = status ?? 1
