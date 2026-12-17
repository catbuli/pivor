import compare from 'semver/functions/compare.js'
import type {
  DownloadUpdateRequest,
  InstallUpdateRequest,
  ServiceStopSnapshot,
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
  preparingInstall: boolean
  installing: boolean
  readyVersion: string | null
  progress: UpdateInstallProgress | null
  dialogOpen: boolean
  confirmation: { service: ServiceStopSnapshot | null } | null
  notices: UpdateNotice[]
}

type Dependencies = {
  storage: () => Pick<Storage, 'getItem' | 'setItem' | 'removeItem'> | undefined
  checkForUpdates: () => Promise<UpdateCheckResult>
  downloadUpdate: (
    request: DownloadUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
  ) => Promise<void>
  updateStopSnapshot: () => Promise<ServiceStopSnapshot | null>
  installUpdate: (
    request: InstallUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
    beforeInvoke?: () => boolean,
  ) => Promise<boolean>
}

type ReadSettingsState = () => { dirty: boolean; saving: boolean }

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
    preparingInstall: false,
    installing: false,
    readyVersion: null,
    progress: null,
    dialogOpen: false,
    confirmation: null,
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
  const busy = () =>
    state.downloading || state.preparingInstall || state.installing
  const install = async (
    version: string,
    service: ServiceStopSnapshot | null,
    readSettings: ReadSettingsState,
  ) => {
    const readyProgress = state.progress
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
      const installed = await dependencies.installUpdate(
        {
          version,
          service: service && {
            instance_id: service.instance_id,
            active_task_ids: service.active_tasks.map((task) => task.id),
          },
        },
        (progress) => update({ progress }),
        () => !readSettings().saving,
      )
      if (!installed) {
        write(pendingVersionKey, null)
        update({ installing: false, progress: readyProgress })
        return
      }
      update({
        confirmation: null,
        progress: {
          stage: 'restarting',
          downloaded_bytes: 0,
          total_bytes: null,
        },
      })
    } catch (error) {
      write(pendingVersionKey, null)
      update({ installing: false, confirmation: null, progress: null })
      notice({ kind: 'error', error })
    }
  }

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
      if (!state.preparingInstall && !state.installing && !state.confirmation)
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
    prepareInstall: async (readSettings: ReadSettingsState) => {
      const version = state.readyVersion
      if (!version || busy() || state.confirmation || readSettings().saving)
        return
      update({ preparingInstall: true })
      let service: ServiceStopSnapshot | null
      try {
        service = await dependencies.updateStopSnapshot()
      } catch (error) {
        notice({ kind: 'error', error })
        return
      } finally {
        update({ preparingInstall: false })
      }
      const { dirty, saving } = readSettings()
      if (saving) return
      if (dirty || service?.active_tasks.length) {
        update({ confirmation: { service } })
        return
      }
      await install(version, service, readSettings)
    },
    confirmInstall: async (readSettings: ReadSettingsState) => {
      const { readyVersion, confirmation } = state
      if (!readyVersion || !confirmation || busy() || readSettings().saving)
        return
      await install(readyVersion, confirmation.service, readSettings)
    },
    dismissConfirmation: () => {
      if (!state.installing) update({ confirmation: null })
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
