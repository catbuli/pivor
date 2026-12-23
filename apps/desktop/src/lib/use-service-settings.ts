import { translate } from '@/i18n'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, errorMessage, type Snapshot } from '@/api'
import type { AgentConfig, CliConfig, CliId, Settings } from '@/bindings'
import {
  antigravityDomainsError,
  normalizeCliPermissions,
} from '@/lib/cli-permissions'
import { useMcpConnections } from '@/lib/use-mcp-connections'
import { observeTaskRefresh } from '@/lib/task-updates'
import { isPageVisible } from '@/lib/page-visibility'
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
  const [snapshots] = useState(() => latestRequest(api.snapshot))
  const savedSettings = snapshot?.settings
  const dirty = useMemo(
    () =>
      !!form &&
      !!savedSettings &&
      form !== savedSettings &&
      JSON.stringify(form) !== JSON.stringify(savedSettings),
    [form, savedSettings],
  )
  const conflict = dirty && form?.revision !== savedSettings?.revision
  const invalidInactivity =
    form?.task_inactivity_warning_secs != null &&
    form.task_inactivity_timeout_secs != null &&
    form.task_inactivity_warning_secs >= form.task_inactivity_timeout_secs
  const invalidAntigravityDomains = antigravityDomainsError(
    form?.clis.find(({ id }) => id === 'antigravity')?.antigravity_sandbox
      ?.allowed_domains,
  )
  const dirtyRef = useRef(false)
  dirtyRef.current = dirty

  const refresh = useCallback(async () => {
    if (savingRef.current) return
    const request = snapshots.run()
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
  }, [snapshots])
  const refreshAfterScan = useCallback(() => {
    snapshots.invalidate()
    return refresh()
  }, [refresh, snapshots])
  const connections = useMcpConnections(refreshAfterScan)
  useEffect(() => {
    if (isPageVisible()) void refresh()
    return () => snapshots.invalidate()
  }, [refresh, snapshots])

  const checkingVersions =
    snapshot?.clis.some((cli) => cli.startup_checking) ?? false
  useEffect(
    () =>
      observeTaskRefresh(
        () => void refresh(),
        'poll',
        undefined,
        checkingVersions,
      ),
    [checkingVersions, refresh],
  )

  const changeCli = (id: CliId, patch: Partial<CliConfig>) => {
    setForm(
      (value) =>
        value && {
          ...value,
          clis: value.clis.map((cli) =>
            cli.id === id ? { ...cli, ...patch } : cli,
          ),
        },
    )
  }
  const setAgents = (updater: (agents: AgentConfig[]) => AgentConfig[]) => {
    setForm(
      (value) =>
        value && {
          ...value,
          agents: updater(value.agents),
        },
    )
  }
  const save = async () => {
    if (
      !form ||
      !dirty ||
      conflict ||
      invalidInactivity ||
      invalidAntigravityDomains ||
      savingRef.current
    )
      return false
    savingRef.current = true
    snapshots.invalidate()
    setSaving(true)
    setFailedSave(null)
    let saved = false
    try {
      const settings = await api.save({
        ...form,
        clis: form.clis.map(normalizeCliPermissions),
        agents: form.agents.map((agent) => ({
          ...agent,
          name: agent.name.trim(),
          description: agent.description?.trim() || null,
          model: agent.model?.trim() || null,
          reasoning_effort: agent.reasoning_effort?.trim() || null,
          instructions: agent.instructions?.trim() || null,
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
    if (saved) void connections.scan(true)
    else void refresh()
    return saved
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
    invalidAntigravityDomains,
    refresh,
    connections,
    changeCli,
    setAgents,
    save,
    revert,
  }
}
