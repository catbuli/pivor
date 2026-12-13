import { translate } from '@/i18n/locale'
import type {
  CliConfig,
  CliId,
  CliStatus,
  ExecutableCandidate,
  ExecutableCandidates,
  McpClientStatus,
} from '@/bindings'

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

export function isPinnedExecutable(executable: string) {
  return /^(?:\/|[a-z]:[\\/]|\\\\)/i.test(executable)
}

export function executableMode(id: CliId, executable: string) {
  if (executable === cliDefaultExecutables[id])
    return translate('executables.byPriority')
  return translate(
    isPinnedExecutable(executable)
      ? 'executables.fixedPath'
      : 'executables.customCommand',
  )
}

export function selectableExecutable(item: ExecutableCandidate) {
  return (
    !item.startup_checking &&
    (item.startup_verified || item.startup_timeout_secs != null)
  )
}

export function executableCheckDetail(detail: string) {
  const seconds = detail
    .trim()
    .match(
      /^(?:CLI startup check failed: )?CLI command timed out after (\d+(?:\.\d+)?) seconds\. Check the executable in a terminal$/,
    )?.[1]
  if (seconds) return translate('executables.versionTimeout', { seconds })
  const exit = detail
    .trim()
    .match(
      /^(?:CLI startup check failed: )?CLI failed \(exit code (\d+)\)(?:\. Error output: (.+))?$/,
    )
  if (exit)
    return [translate('executables.exitCode', { code: exit[1] }), exit[2]]
      .filter(Boolean)
      .join(' ')
  return detail.trim() || translate('executables.startupFailed')
}

export function executableChoices(scan: ExecutableCandidates) {
  const visible = (item: ExecutableCandidate) =>
    item.startup_checking || selectableExecutable(item)
  return {
    preferred: scan.candidates.find(
      (item) => item.path === scan.preferred_path,
    ),
    available: scan.candidates.filter(visible),
    unavailable: scan.candidates.filter((item) => !visible(item)),
    truncated: scan.truncated,
  }
}

export function selectedExecutable(
  id: CliId,
  executable: string,
  choices?: ReturnType<typeof executableChoices>,
) {
  const path =
    executable === cliDefaultExecutables[id]
      ? choices?.preferred?.path
      : executable
  return choices?.available.find((item) => item.path === path)
}

export function executableOrigin(candidate?: ExecutableCandidate) {
  if (!candidate) return ''
  return [
    candidate.version,
    candidate.discovered_via &&
      translate(`executables.${candidate.discovered_via}`),
    candidate.bundled_app &&
      translate('executables.appBundled', { app: candidate.bundled_app }),
  ]
    .filter(Boolean)
    .join(' · ')
}

export function canInstallMcp(client?: McpClientStatus, replace = false) {
  return (
    !!client?.detected &&
    !!client.locations &&
    !!client.config_path &&
    client.locations.target_source !== 'invalid' &&
    !!client.revision &&
    (client.state === 'ready' ||
      ((client.state === 'conflict' || client.state === 'different_command') &&
        replace) ||
      mcpNeedsUpdate(client))
  )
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
  if (status.startup_checking && status.resolved_path)
    return { label: translate('agent.versionChecking'), tone: 'muted' }
  if (status.startup_timeout_secs != null && status.resolved_path)
    return {
      label: translate('executables.versionTimeout', {
        seconds: status.startup_timeout_secs,
      }),
      tone: 'warning',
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
  if (client.state === 'different_command')
    return { label: translate('mcp.commandChanged'), tone: 'warning' }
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
  if (client?.detected && !client.executable && !status?.resolved_path)
    return { label: translate('mcp.configOnly'), tone: 'muted' }
  const cli = agentCliState(agent, status)
  const mcp = agentMcpState(client)
  if (cli.tone === 'danger') return cli
  if (mcp.tone === 'danger' || mcp.tone === 'warning') return mcp
  return cli
}
