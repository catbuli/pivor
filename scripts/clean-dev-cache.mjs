import { execFileSync } from 'node:child_process'
import { opendir } from 'node:fs/promises'
import { join } from 'node:path'
import { cargoMetadata, projectRoot } from './paths.mjs'

const objectLimit = 50_000

export async function needsDevClean(metadata, limit = objectLimit) {
  const targets = new Set(
    metadata.packages.flatMap(({ targets }) =>
      targets.map(({ name }) => name.replaceAll('-', '_')),
    ),
  )
  const root = metadata.build_directory ?? metadata.target_directory
  let count = 0
  try {
    const deps = await opendir(join(root, 'debug', 'deps'), { bufferSize: 512 })
    for await (const file of deps) {
      if (!file.isFile() || !file.name.endsWith('.rcgu.o')) continue
      const [target] = file.name.split(/[.-]/, 1)
      if (!targets.has(target)) continue
      count += 1
      if (count > limit) return true
    }
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  return false
}

if (import.meta.main && process.platform === 'darwin') {
  try {
    if (await needsDevClean(cargoMetadata())) {
      console.log(
        `[dev] Found over ${objectLimit.toLocaleString('en-US')} object files. Cleaning workspace build artifacts.`,
      )
      execFileSync(
        'cargo',
        ['clean', '--profile', 'dev', '--workspace', '--frozen'],
        {
          cwd: projectRoot,
          stdio: 'inherit',
        },
      )
    }
  } catch (error) {
    console.warn(
      `[dev] Cache check or cleanup failed. Continuing startup. ${error.message}`,
    )
  }
}
