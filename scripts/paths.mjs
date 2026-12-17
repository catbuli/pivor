import { execFileSync } from 'node:child_process'
import { resolve } from 'node:path'

export const projectRoot = resolve(import.meta.dirname, '..')
export const desktopDirectory = resolve(projectRoot, 'apps/desktop')
export const tauriBundleConfig = 'src-tauri/tauri.bundle.conf.json'
export const macosAppName = 'Pivor.app'

export function cargoMetadata() {
  const metadata = execFileSync(
    'cargo',
    ['metadata', '--no-deps', '--format-version', '1'],
    { cwd: projectRoot, encoding: 'utf8' },
  )
  return JSON.parse(metadata)
}

export function cargoTargetDirectory() {
  return cargoMetadata().target_directory
}
