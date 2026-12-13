import { translate } from '@/i18n'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/api'
import type { CliId, InstallMcpResult, McpClientStatus } from '@/bindings'
import { useToast } from '@/lib/use-toast'
import { canInstallMcp } from '@/lib/cli-labels'

export function useMcpConnections(onScan: () => Promise<unknown>) {
  const [clients, setClients] = useState<McpClientStatus[]>([])
  const [scanning, setScanning] = useState(true)
  const [installing, setInstalling] = useState<CliId | null>(null)
  const [checking, setChecking] = useState<CliId | null>(null)
  const [scanError, setScanError] = useState('')
  const notify = useToast()
  const [results, setResults] = useState<
    Partial<Record<CliId, InstallMcpResult>>
  >({})
  const busy = useRef(false)
  const generation = useRef(0)
  const [scanId, setScanId] = useState(0)
  const pendingScan = useRef(false)

  const scan = useCallback(
    async (reportFailure = false, refresh = true) => {
      if (busy.current) {
        pendingScan.current = true
        return
      }
      const current = ++generation.current
      setScanId(current)
      setScanning(true)
      setScanError('')
      try {
        const next = await api.connections(refresh)
        if (current === generation.current) setClients(next)
      } catch (error) {
        if (current !== generation.current) return
        const message = errorMessage(error)
        setScanError(message)
        if (reportFailure)
          notify({
            tone: 'error',
            message: () => translate('mcp.scanFailed', { message }),
          })
      } finally {
        if (current === generation.current) await onScan()
        if (current === generation.current) setScanning(false)
      }
    },
    [notify, onScan],
  )

  useEffect(() => {
    void scan()
    return () => {
      generation.current += 1
    }
  }, [scan])

  const syncEnvironment = useCallback(() => scan(false, false), [scan])

  const finish = () => {
    busy.current = false
    if (pendingScan.current) {
      pendingScan.current = false
      void scan(true)
    }
  }

  const install = async (
    client: McpClientStatus,
    replace: boolean,
    confirmed = false,
  ) => {
    if (
      busy.current ||
      scanning ||
      scanError ||
      !canInstallMcp(client, replace) ||
      (client.locations?.review_reason && !confirmed)
    )
      return
    busy.current = true
    setInstalling(client.id)
    setResults((current) => ({ ...current, [client.id]: undefined }))
    try {
      const result = await api.installMcp({
        target_cli_id: client.id,
        expected_revision: client.revision,
        replace,
        confirm_target: confirmed,
      })
      setResults((current) => ({ ...current, [client.id]: result }))
      setClients((current) =>
        current.map((item) => (item.id === client.id ? result.client : item)),
      )
      notify({
        tone: 'success',
        message: () =>
          translate(result.changed ? 'mcp.installed' : 'mcp.alreadyMatches'),
      })
    } catch (error) {
      notify({
        tone: 'error',
        message: () =>
          translate('mcp.installFailed', { error: errorMessage(error) }),
      })
    } finally {
      setInstalling(null)
      finish()
    }
  }

  const check = async (client: McpClientStatus) => {
    if (busy.current || scanning || scanError || client.state !== 'installed')
      return
    busy.current = true
    setChecking(client.id)
    try {
      const result = await api.checkMcp({
        target_cli_id: client.id,
        expected_revision: client.revision,
      })
      setClients((current) =>
        current.map((item) => (item.id === client.id ? result : item)),
      )
      const protocol = result.diagnostics.protocol
      if (protocol)
        notify({
          tone: protocol.passed ? 'success' : 'warning',
          message: () =>
            protocol.passed
              ? translate('mcp.protocolPassed')
              : translate('mcp.protocolFailed'),
        })
    } catch (error) {
      notify({
        tone: 'error',
        message: () =>
          translate('mcp.checkFailed', { error: errorMessage(error) }),
      })
    } finally {
      setChecking(null)
      finish()
    }
  }

  return {
    clients,
    scanning,
    installing,
    checking,
    scanError,
    results,
    scan,
    scanId,
    syncEnvironment,
    install,
    check,
  }
}

export type McpConnections = ReturnType<typeof useMcpConnections>
