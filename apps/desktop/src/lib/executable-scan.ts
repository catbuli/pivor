import { api, errorMessage } from '@/api'
import type {
  CliId,
  ExecutableCandidate,
  ExecutableCandidates,
} from '@/bindings'
import { translate } from '@/i18n/locale'
import { cliDefaultExecutables } from '@/lib/cli-labels'

const concurrentChecks = 4

export async function checkExecutable(
  cliId: CliId,
  executable: string,
  discover = api.discoverExecutables,
) {
  const result = await discover({ cli_id: cliId, executable, mode: 'check' })
  return result.candidates.find((item) => item.path === result.resolved_path)
}

export async function scanExecutables(
  cliId: CliId,
  executable: string,
  current: () => boolean,
  publish: (scan: ExecutableCandidates) => void,
  discover = api.discoverExecutables,
) {
  let scan = await discover({ cli_id: cliId, executable, mode: 'list' })
  if (!current()) return
  if (!scan.preferred_path && executable === cliDefaultExecutables[cliId])
    scan = { ...scan, preferred_path: scan.resolved_path }
  publish(scan)
  const pending = scan.candidates.filter((item) => item.startup_checking)
  const worker = async () => {
    while (current()) {
      const item = pending.shift()
      if (!item) return
      let update: ExecutableCandidate = { ...item, startup_checking: false }
      try {
        const result = await checkExecutable(cliId, item.path, discover)
        if (result?.path === item.path) {
          update = {
            ...update,
            startup_verified: result.startup_verified,
            startup_timeout_secs: result.startup_timeout_secs,
            version: result.version,
            detail: result.detail,
          }
        } else {
          update.detail = translate('executables.notFound')
        }
      } catch (error) {
        update.detail = errorMessage(error)
      }
      if (!current()) return
      scan = {
        ...scan,
        candidates: scan.candidates.map((entry) =>
          entry.path === item.path ? update : entry,
        ),
      }
      publish(scan)
    }
  }
  await Promise.all(
    Array.from({ length: Math.min(concurrentChecks, pending.length) }, worker),
  )
}
