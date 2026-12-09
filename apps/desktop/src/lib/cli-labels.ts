import { translate } from '@/i18n/locale'
import type { CliConfig, CliId, CliStatus, McpClientStatus } from '@/bindings'

import type { StatusTone } from '@/components/shared/status-badge'

export type CliState = { label: string; shortLabel?: string; tone: StatusTone }

export const cliNames: Record<CliId, string> = {
  codex: 'Codex',
  antigravity: 'Antigravity',
  zcode: 'ZCode',
  deepseek: 'DeepSeek Harness',
  hermes: 'Hermes Agent',
  claude: 'Claude Code',
}

export const cliDefaultExecutables: Record<CliId, string> = {
  codex: 'codex',
  antigravity: 'agy',
  zcode: 'zcode',
  deepseek: 'dsh',
  hermes: 'hermes',
  claude: 'claude',
}

export const cliIds = Object.keys(cliNames) as CliId[]

export function executableOrigin(path: string) {
  const normalizedPath = path.replaceAll('\\', '/')
  const applicationName = normalizedPath.match(/(?:^|\/)([^/]+\.app)\//i)?.[1]
  if (applicationName)
    return translate('executables.appBundled', { app: applicationName })
  return translate('executables.standalone')
}

export function detectedCliIds(
  statuses: CliStatus[] | undefined,
  clients: McpClientStatus[],
) {
  return cliIds.filter(
    (id) =>
      !!statuses?.find((status) => status.config.id === id)?.resolved_path ||
      !!clients.find((client) => client.id === id)?.executable,
  )
}

export function agentCliState(agent?: CliConfig, status?: CliStatus): CliState {
  if (!agent || !status)
    return { label: translate('agent.checkPending'), tone: 'muted' }
  if (
    status.config.executable !== agent.executable ||
    (agent.enabled && !status.config.enabled)
  )
    return { label: translate('agent.saveToCheckStatus'), tone: 'muted' }
  if (!agent.enabled)
    return {
      label: status.resolved_path
        ? translate('agent.cliFoundDisabled')
        : translate('agent.cliNotFound'),
      shortLabel: status.resolved_path
        ? translate('dashboard.disabled')
        : undefined,
      tone: 'muted',
    }
  return status.startup_verified
    ? {
        label: translate('agent.cliReady'),
        shortLabel: translate('dashboard.ready'),
        tone: 'success',
      }
    : {
        label: status.resolved_path
          ? translate('agent.cliStartupFailed')
          : translate('agent.cliNotFound'),
        tone: 'danger',
      }
}

export function agentMcpState(client?: McpClientStatus): CliState {
  if (!client) return { label: translate('agent.mcpUnchecked'), tone: 'muted' }
  if (client.state === 'conflict')
    return { label: translate('agent.mcpConflict'), tone: 'danger' }
  if (client.state === 'invalid')
    return { label: translate('agent.mcpInvalid'), tone: 'danger' }
  if (client.diagnostics?.protocol?.passed === false)
    return { label: translate('agent.mcpFailed'), tone: 'danger' }
  if (client.items.some((item) => item.state === 'invalid'))
    return { label: translate('agent.mcpInvalid'), tone: 'danger' }
  if (client.items.some((item) => item.state === 'conflict'))
    return { label: translate('agent.mcpConflict'), tone: 'danger' }
  if (client.state !== 'installed')
    return {
      label: translate('agent.mcpMissing'),
      shortLabel: translate('dashboard.notConnected'),
      tone: 'muted',
    }
  if (mcpNeedsUpdate(client))
    return { label: translate('agent.mcpOutdated'), tone: 'warning' }
  return {
    label: translate('agent.mcpInstalled'),
    shortLabel: translate('dashboard.connected'),
    tone: 'success',
  }
}

export function mcpNeedsUpdate(client?: McpClientStatus) {
  return (
    !!client &&
    client.state === 'installed' &&
    (!client.tracks_client ||
      client.items.some((item) => item.state !== 'ready'))
  )
}

export function agentNavigationState(
  agent?: CliConfig,
  status?: CliStatus,
  client?: McpClientStatus,
): CliState {
  const cli = agentCliState(agent, status)
  const mcp = agentMcpState(client)
  if (cli.tone === 'danger') return cli
  if (mcp.tone === 'danger' || mcp.tone === 'warning') return mcp
  return cli
}
