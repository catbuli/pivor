import { useSyncExternalStore } from 'react'
import { api } from '@/api'
import { createClientUpdateStore } from './client-update-store'

export { hasUpdateNotice } from './client-update-store'

const store = createClientUpdateStore({
  storage: () => globalThis.localStorage,
  checkForUpdates: api.checkForUpdates,
  downloadUpdate: api.downloadUpdate,
  installUpdate: api.installUpdate,
})

export function useClientUpdates() {
  return useSyncExternalStore(store.subscribe, store.getSnapshot)
}

export const setAutoCheckUpdates = store.setAutoCheck
export const checkClientUpdates = store.check
export const openUpdateDialog = store.openDialog
export const closeUpdateDialog = store.closeDialog
export const skipClientUpdate = store.skip
export const downloadClientUpdate = store.download
export const installClientUpdate = store.install
export const dismissUpdateConfirmation = store.dismissConfirmation
export const completeClientUpdate = store.completeUpdate
export const takeUpdateNotices = store.takeNotices
export const acceptManualDownload = store.acceptManualDownload
