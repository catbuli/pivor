import { translate } from '@/i18n'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage, type Snapshot } from '@/api'
import type { CliConfig, CliId, Settings } from '@/bindings'
import { useMcpConnections } from '@/lib/use-mcp-connections'
import { observeTaskUpdates, taskPollInterval } from '@/lib/task-updates'
import { useToast } from '@/lib/use-toast'
import { latestRequest } from '@/lib/latest-request'

export function useServiceSettings() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [form, setForm] = useState<Settings | null>(null)
  const [connectionError, setConnectionError] = useState('')
  const notify = useToast()
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [failedSave, setFailedSave] = useState<{
    form: Settings
    message: string
    invalidWorkspace: boolean
  } | null>(null)
  const savingRef = useRef(false)
  const snapshots = useRef(latestRequest(() => api.snapshot()))
  const dirty =
    !!form &&
    !!snapshot &&
    JSON.stringify(form) !== JSON.stringify(snapshot.settings)
  const conflict = dirty && form.revision !== snapshot.settings.revision
  const invalidInactivity =
    form?.task_inactivity_warning_secs != null &&
    form.task_inactivity_timeout_secs != null &&
    form.task_inactivity_warning_secs >= form.task_inactivity_timeout_secs
  const dirtyRef = useRef(false)
  dirtyRef.current = dirty

  const refresh = useCallback(async () => {
    if (savingRef.current) return
    const request = snapshots.current.run()
    try {
      const value = await request.request
      if (!request.current()) return
      setSnapshot(value)
      if (!dirtyRef.current) setForm(value.settings)
      setConnectionError('')
      return value
    } catch (error) {
      if (request.current()) setConnectionError(errorMessage(error))
    } finally {
      if (request.current()) setLoading(false)
      request.finish()
    }
  }, [])
  const refreshAfterScan = useCallback(() => {
    snapshots.current.invalidate()
    return refresh()
  }, [refresh])
  const connections = useMcpConnections(refreshAfterScan)
  useEffect(() => {
    void refresh()
    let interval: ReturnType<typeof setInterval>
    const rearm = () => {
      clearInterval(interval)
      interval = setInterval(() => void refresh(), taskPollInterval())
    }
    rearm()
    const stop = observeTaskUpdates((_, event) => {
      if (event) return
      rearm()
      void refresh()
    })
    return () => {
      snapshots.current.invalidate()
      stop()
      clearInterval(interval)
    }
  }, [refresh])

  const checkingVersions = snapshot?.agents.some(
    (agent) => agent.startup_checking,
  )
  useEffect(() => {
    if (!checkingVersions) return
    const interval = setInterval(() => void refresh(), 1000)
    return () => clearInterval(interval)
  }, [checkingVersions, refresh])

  const changeAgent = (id: CliId, patch: Partial<CliConfig>) => {
    setForm(
      (value) =>
        value && {
          ...value,
          agents: value.agents.map((agent) =>
            agent.id === id ? { ...agent, ...patch } : agent,
          ),
        },
    )
  }
  const save = async () => {
    if (!form || !dirty || conflict || invalidInactivity || savingRef.current)
      return
    savingRef.current = true
    snapshots.current.invalidate()
    setSaving(true)
    setFailedSave(null)
    let saved = false
    try {
      const settings = await api.save({
        ...form,
        agents: form.agents.map((agent) => ({
          ...agent,
          codex_sandbox: {
            network_access: agent.codex_sandbox?.network_access ?? false,
            writable_roots: (agent.codex_sandbox?.writable_roots ?? [])
              .map((path) => path.trim())
              .filter(Boolean),
          },
        })),
        workspaces: form.workspaces.map((path) => path.trim()).filter(Boolean),
      })
      dirtyRef.current = false
      setForm(settings)
      setSnapshot((value) => value && { ...value, settings })
      saved = true
      notify({ tone: 'success', message: () => translate('settings.saved') })
    } catch (error) {
      const code =
        error && typeof error === 'object' && 'code' in error
          ? error.code
          : undefined
      if (code === 'settings_changed') {
        notify({
          tone: 'warning',
          message: () => translate('settings.conflict'),
        })
      } else {
        setFailedSave({
          form,
          message: errorMessage(error),
          invalidWorkspace: code === 'invalid_workspace',
        })
      }
    } finally {
      savingRef.current = false
      setSaving(false)
    }
    if (saved) await connections.scan(true)
    else await refresh()
  }

  const revert = () => {
    if (!snapshot) return
    dirtyRef.current = false
    setForm(snapshot.settings)
  }

  return {
    snapshot,
    form,
    setForm,
    connectionError,
    loading,
    saving,
    dirty,
    conflict,
    saveError: failedSave?.form === form ? failedSave.message : '',
    invalidWorkspace: failedSave?.form === form && failedSave.invalidWorkspace,
    invalidInactivity,
    refresh,
    connections,
    changeAgent,
    save,
    revert,
  }
}
