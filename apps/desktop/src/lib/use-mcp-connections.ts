import { translate } from '@/i18n'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/api'
import type { CliId, InstallMcpResult, McpClientStatus } from '@/bindings'
import { useToast } from '@/lib/use-toast'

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

  const scan = useCallback(
    async (reportFailure = false) => {
      if (busy.current) return
      busy.current = true
      setScanning(true)
      setScanError('')
      try {
        setClients(await api.connections())
      } catch (error) {
        const message = errorMessage(error)
        setScanError(message)
        if (reportFailure)
          notify({
            tone: 'error',
            message: () => translate('mcp.scanFailed', { message }),
          })
      } finally {
        await onScan()
        busy.current = false
        setScanning(false)
      }
    },
    [notify, onScan],
  )

  useEffect(() => {
    void scan()
  }, [scan])

  const install = async (client: McpClientStatus, replace: boolean) => {
    if (busy.current || scanError) return
    busy.current = true
    setInstalling(client.id)
    setResults((current) => ({ ...current, [client.id]: undefined }))
    try {
      const result = await api.installMcp({
        target_cli_id: client.id,
        expected_revision: client.revision,
        replace,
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
      busy.current = false
      setInstalling(null)
    }
  }

  const check = async (client: McpClientStatus) => {
    if (busy.current || scanError) return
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
      busy.current = false
      setChecking(null)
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
    install,
    check,
  }
}

export type McpConnections = ReturnType<typeof useMcpConnections>
