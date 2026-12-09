import { execFileSync } from 'node:child_process'
import {
  accessSync,
  constants,
  globSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
  unlinkSync,
} from 'node:fs'
import { homedir } from 'node:os'
import { delimiter, resolve, sep } from 'node:path'
import { parseArgs } from 'node:util'
import {
  macosAppName as appName,
  cargoTargetDirectory,
  projectRoot as root,
} from './paths.mjs'

const bundleDir = resolve(cargoTargetDirectory(), 'release/bundle')
const sourceApp = resolve(bundleDir, 'macos', appName)
const dmgDir = resolve(bundleDir, 'dmg')
const cliPath = 'Contents/MacOS/pivor'
const buildArgs = ['scripts/bundle.mjs', '--bundles', 'app,dmg']

function resolveDirectory(path) {
  if (!path) throw new Error('The installation directory cannot be empty')
  if (path === '~') return homedir()
  return resolve(
    path.startsWith('~/') ? resolve(homedir(), path.slice(2)) : path,
  )
}

function validateApp(app) {
  if (!lstatSync(app, { throwIfNoEntry: false })?.isDirectory())
    throw new Error(`App bundle not found: ${app}`)
  const cli = resolve(app, cliPath)
  if (!lstatSync(cli, { throwIfNoEntry: false })?.isFile())
    throw new Error(`CLI not found in the app bundle: ${cli}`)
  accessSync(cli, constants.X_OK)
}

function replaceApp(appDir, app) {
  const existing = lstatSync(app, { throwIfNoEntry: false })
  if (existing && !existing.isDirectory() && !existing.isSymbolicLink())
    throw new Error(
      `Another file already exists at the app installation path: ${app}`,
    )

  const tempDir = mkdtempSync(resolve(appDir, '.pivor-'))
  const staged = resolve(tempDir, appName)
  const backup = resolve(tempDir, 'previous.app')
  let hasBackup = false
  try {
    execFileSync('/usr/bin/ditto', [sourceApp, staged], { stdio: 'inherit' })
    validateApp(staged)
    if (existing) {
      renameSync(app, backup)
      hasBackup = true
    }
    renameSync(staged, app)
    hasBackup = false
  } catch (error) {
    if (hasBackup) {
      try {
        renameSync(backup, app)
        hasBackup = false
      } catch {
        throw new Error(
          `Could not replace the app. The previous app is still at ${backup}: ${error.message}`,
        )
      }
    }
    throw error
  } finally {
    if (!hasBackup) rmSync(tempDir, { recursive: true, force: true })
  }
}

function install(appDir, cliDir) {
  mkdirSync(appDir, { recursive: true })
  const resolvedAppDir = realpathSync(appDir)
  const app = resolve(resolvedAppDir, appName)
  const source = realpathSync(sourceApp)
  if (app === source || app.startsWith(`${source}${sep}`))
    throw new Error(
      `The app installation path is inside the build output directory: ${app}`,
    )

  mkdirSync(cliDir, { recursive: true })
  const link = resolve(realpathSync(cliDir), 'pivor')
  if (link.startsWith(`${app}${sep}`))
    throw new Error(
      `The CLI installation path is inside the app bundle: ${link}`,
    )

  const existing = lstatSync(link, { throwIfNoEntry: false })
  if (existing && !existing.isSymbolicLink())
    throw new Error(
      `Another file already exists at the CLI installation path: ${link}`,
    )

  replaceApp(resolvedAppDir, app)
  if (existing) unlinkSync(link)
  symlinkSync(resolve(appDir, appName, cliPath), link)
}

function main() {
  const { values } = parseArgs({
    options: {
      'skip-install': { type: 'boolean' },
      'skip-build': { type: 'boolean' },
      'app-dir': { type: 'string', default: '/Applications' },
      'cli-dir': { type: 'string', default: resolve(homedir(), '.local/bin') },
      'dry-run': { type: 'boolean' },
    },
  })
  const {
    'skip-build': skipBuild,
    'skip-install': skipInstall,
    'dry-run': dryRun,
    'app-dir': appDirectory,
    'cli-dir': cliDirectory,
  } = values
  const appDir = resolveDirectory(appDirectory)
  const cliDir = resolveDirectory(cliDirectory)
  const app = resolve(appDir, appName)
  const link = resolve(cliDir, 'pivor')

  if (dryRun) {
    console.log('Dry run')
    if (skipBuild) console.log(`Using existing app bundle: ${sourceApp}`)
    else console.log([process.execPath, ...buildArgs].join(' '))
    console.log(`App bundle: ${sourceApp}`)
    console.log(`DMG: ${resolve(dmgDir, 'Pivor_*.dmg')}`)
    if (!skipInstall) {
      console.log(`Copy and replace the app with ditto: ${app}`)
      console.log(
        `Create ${cliDir} and point the symlink ${link} to ${resolve(app, cliPath)}`,
      )
    }
    return
  }

  if (process.platform !== 'darwin')
    throw new Error('This command runs only on macOS')

  if (!skipBuild)
    execFileSync(process.execPath, buildArgs, { cwd: root, stdio: 'inherit' })
  validateApp(sourceApp)
  const dmgs = globSync('Pivor_*.dmg', { cwd: dmgDir }).sort()
  if (!skipBuild && dmgs.length === 0)
    throw new Error(`DMG not found: ${dmgDir}`)

  if (!skipInstall) install(appDir, cliDir)
  console.log(skipInstall ? 'Build artifacts' : 'Installation complete')
  console.log(`App ${skipInstall ? sourceApp : app}`)
  if (dmgs.length === 0) console.log(`DMG not found in ${dmgDir}`)
  for (const dmg of dmgs) console.log(`DMG ${resolve(dmgDir, dmg)}`)
  if (!skipInstall) {
    console.log(`CLI ${link}`)
    const pathEntries = (process.env.PATH ?? '').split(delimiter)
    if (!pathEntries.some((entry) => resolve(entry) === cliDir)) {
      const shellDir = `'${cliDir.replaceAll("'", "'\\''")}'`
      console.log(
        `Add this line to your shell configuration, such as ~/.zshrc: export PATH=${shellDir}:"$PATH"`,
      )
    }
  }
}

try {
  main()
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
}
