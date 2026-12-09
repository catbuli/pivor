import compare from 'semver/functions/compare.js'
import type {
  DownloadUpdateRequest,
  InstallUpdateRequest,
  UpdateCheckResult,
  UpdateInstallProgress,
} from '../bindings'

const autoCheckKey = 'pivor.autoCheckUpdates'
const skippedVersionKey = 'pivor.skippedUpdateVersion'
const pendingVersionKey = 'pivor.pendingUpdatedVersion'

type UpdateNotice =
  | { kind: 'error'; error: unknown }
  | { kind: 'current' | 'updated'; version: string }
  | { kind: 'unconfigured' }

type UpdateState = {
  autoCheck: boolean
  skippedVersion: string | null
  result: UpdateCheckResult | null
  checking: boolean
  downloading: boolean
  installing: boolean
  readyVersion: string | null
  progress: UpdateInstallProgress | null
  dialogOpen: boolean
  confirmTasks: boolean
  notices: UpdateNotice[]
}

type Dependencies = {
  storage: () => Pick<Storage, 'getItem' | 'setItem' | 'removeItem'> | undefined
  checkForUpdates: () => Promise<UpdateCheckResult>
  downloadUpdate: (
    request: DownloadUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
  ) => Promise<void>
  installUpdate: (
    request: InstallUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
  ) => Promise<void>
}

export function hasUpdateNotice(state: UpdateState) {
  return !!(
    state.readyVersion ||
    (state.result?.update_available &&
      state.result.latest_version !== state.skippedVersion)
  )
}

export function compareUpdateVersions(left: string, right: string) {
  try {
    return compare(left, right)
  } catch {
    return null
  }
}

export function createClientUpdateStore(dependencies: Dependencies) {
  const listeners = new Set<() => void>()
  const read = (key: string) => {
    try {
      return dependencies.storage()?.getItem(key) ?? null
    } catch {
      return null
    }
  }
  const write = (key: string, value: string | null) => {
    try {
      const storage = dependencies.storage()
      if (value === null) storage?.removeItem(key)
      else storage?.setItem(key, value)
    } catch {}
  }
  let state: UpdateState = {
    autoCheck: read(autoCheckKey) !== 'false',
    skippedVersion: read(skippedVersionKey),
    result: null,
    checking: false,
    downloading: false,
    installing: false,
    readyVersion: null,
    progress: null,
    dialogOpen: false,
    confirmTasks: false,
    notices: [],
  }
  let pending: { promise: Promise<void>; manual: boolean } | null = null
  let prompted = false
  const update = (patch: Partial<UpdateState>) => {
    state = { ...state, ...patch }
    for (const listener of listeners) listener()
  }
  const notice = (value: UpdateNotice) =>
    update({ notices: [...state.notices, value] })
  const clearSkipped = () => {
    write(skippedVersionKey, null)
    update({ skippedVersion: null })
  }
  const openDialog = () => {
    if (!state.result?.update_available && !state.readyVersion) return
    prompted = true
    update({ dialogOpen: true })
  }
  const busy = () => state.downloading || state.installing

  return {
    getSnapshot: () => state,
    subscribe: (listener: () => void) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    setAutoCheck: (autoCheck: boolean) => {
      write(autoCheckKey, String(autoCheck))
      update({ autoCheck })
    },
    check: (silent = false): Promise<void> => {
      if (busy() || state.readyVersion) {
        if (!silent) openDialog()
        return Promise.resolve()
      }
      if (pending) {
        if (!silent) pending.manual = true
        return pending.promise
      }
      update({ checking: true })
      const operation = { manual: !silent, promise: Promise.resolve() }
      pending = operation
      operation.promise = Promise.resolve()
        .then(() => dependencies.checkForUpdates())
        .then(
          (result) => {
            update({
              result,
              progress: null,
              dialogOpen: result.update_available && state.dialogOpen,
            })
            if (
              result.latest_version &&
              state.skippedVersion &&
              (compareUpdateVersions(
                result.latest_version,
                state.skippedVersion,
              ) ?? 0) > 0
            )
              clearSkipped()
            if (result.update_available) {
              if (operation.manual || (hasUpdateNotice(state) && !prompted))
                openDialog()
            } else if (operation.manual) {
              notice(
                result.configured
                  ? { kind: 'current', version: result.current_version }
                  : { kind: 'unconfigured' },
              )
            }
          },
          (error: unknown) => {
            if (operation.manual) notice({ kind: 'error', error })
          },
        )
        .finally(() => {
          pending = null
          update({ checking: false })
        })
      return operation.promise
    },
    openDialog,
    closeDialog: () => {
      if (!state.installing && !state.confirmTasks)
        update({ dialogOpen: false })
    },
    skip: () => {
      const version = state.result?.latest_version
      if (!version || busy() || state.readyVersion) return
      write(skippedVersionKey, version)
      update({ skippedVersion: version, dialogOpen: false })
    },
    download: async () => {
      const version = state.result?.latest_version
      if (!version || busy() || state.readyVersion || state.checking) return
      clearSkipped()
      update({
        downloading: true,
        dialogOpen: true,
        progress: { stage: 'checking', downloaded_bytes: 0, total_bytes: null },
      })
      try {
        await dependencies.downloadUpdate({ version }, (progress) =>
          update({ progress }),
        )
        update({
          readyVersion: version,
          progress: {
            stage: 'ready',
            downloaded_bytes: state.progress?.downloaded_bytes ?? 0,
            total_bytes: state.progress?.total_bytes ?? null,
          },
        })
      } catch (error) {
        update({ progress: null })
        notice({ kind: 'error', error })
      } finally {
        update({ downloading: false })
      }
    },
    install: async (cancelActiveTasks = false) => {
      const version = state.readyVersion
      if (!version || busy()) return
      update({
        installing: true,
        progress: {
          stage: 'stopping_service',
          downloaded_bytes: 0,
          total_bytes: null,
        },
      })
      write(pendingVersionKey, version)
      try {
        await dependencies.installUpdate(
          { version, cancel_active_tasks: cancelActiveTasks },
          (progress) => update({ progress }),
        )
        update({
          confirmTasks: false,
          progress: {
            stage: 'restarting',
            downloaded_bytes: 0,
            total_bytes: null,
          },
        })
      } catch (error) {
        write(pendingVersionKey, null)
        const activeTasks =
          typeof error === 'object' &&
          error !== null &&
          'code' in error &&
          error.code === 'active_tasks_running'
        update({ installing: false, confirmTasks: activeTasks, progress: null })
        if (!activeTasks) notice({ kind: 'error', error })
      }
    },
    dismissConfirmation: () => {
      if (!state.installing) update({ confirmTasks: false })
    },
    completeUpdate: (version: string) => {
      const target = read(pendingVersionKey)
      if (!target) return
      const comparison = compareUpdateVersions(version, target)
      if (comparison === null) {
        write(pendingVersionKey, null)
        return
      }
      if (comparison < 0) return
      write(pendingVersionKey, null)
      notice({ kind: 'updated', version })
    },
    takeNotices: () => {
      const notices = state.notices
      if (notices.length) update({ notices: [] })
      return notices
    },
    acceptManualDownload: clearSkipped,
  }
}
