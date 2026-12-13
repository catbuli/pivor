import { useI18n, type MessageKey } from '@/i18n'
import { useEffect, useState } from 'react'
import { Collapsible, Dialog } from 'radix-ui'
import { ChevronRight, Plug, Plus, RefreshCw } from 'lucide-react'
import type { CliId, McpCheckItemState } from '@/bindings'
import type { McpConnections } from '@/lib/use-mcp-connections'
import {
  agentMcpState,
  canInstallMcp,
  cliNames,
  mcpNeedsUpdate,
} from '@/lib/cli-labels'
import { ExecutionLocation, ReviewTarget } from '@/components/agent-locations'
import { mcpDetail, mcpItemLabel } from '@/lib/mcp-labels'
import { taskStateName, taskStateTones } from '@/lib/task-labels'
import { EmptyState } from '@/components/shared/empty-state'
import { CopyButton } from '@/components/shared/copy-button'
import { KeyValueList } from '@/components/shared/key-value-list'
import { Section } from '@/components/shared/section'
import { StatusBadge, type StatusTone } from '@/components/shared/status-badge'
import { SurfaceCard } from '@/components/shared/surface-card'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { FieldLabel } from '@/components/ui/field'

const checkStates: Record<
  McpCheckItemState,
  { label: MessageKey; tone: StatusTone }
> = {
  ready: { label: 'mcp.checkReady', tone: 'success' },
  outdated: { label: 'mcp.checkOutdated', tone: 'warning' },
  conflict: { label: 'mcp.checkConflict', tone: 'danger' },
  missing: { label: 'mcp.checkMissing', tone: 'muted' },
  invalid: { label: 'mcp.checkInvalid', tone: 'danger' },
}

function EvidenceTime({ value }: { value: string }) {
  const { locale } = useI18n()
  return (
    <time className="block text-muted-foreground tabular-nums" dateTime={value}>
      {new Date(value).toLocaleString(locale)}
    </time>
  )
}

export function AgentMcpConnection({
  agent,
  connections,
  disabled,
  unsaved,
}: {
  agent: CliId
  connections: McpConnections
  disabled: boolean
  unsaved: boolean
}) {
  const { t } = useI18n()
  const [replace, setReplace] = useState(false)
  const [reviewing, setReviewing] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const {
    clients,
    scanning,
    installing,
    checking,
    scanError,
    results,
    install,
    check,
  } = connections
  const client = clients.find((item) => item.id === agent)
  const items = client?.items ?? []
  const result =
    results[agent]?.client.revision === client?.revision
      ? results[agent]
      : undefined
  const conflict =
    client?.state === 'conflict' || client?.state === 'different_command'
  const installed = client?.state === 'installed'
  const blocked =
    disabled || scanning || !!installing || !!checking || !!scanError
  const update = mcpNeedsUpdate(client)
  const locations = client?.locations
  const reason = locations?.review_reason
  const canInstall = !blocked && canInstallMcp(client, replace)
  const summary = agentMcpState(scanError ? undefined : client)
  const { protocol, connection, task } = client?.diagnostics ?? {}
  const protocolDetail = protocol ? mcpDetail(protocol.detail) : ''
  const readyCount = t('mcp.readyCount', {
    ready: items.filter((item) => item.state === 'ready').length,
    total: items.length,
  })
  const installLabel = reason
    ? t(update ? 'locations.reviewUpdate' : 'locations.review')
    : update
      ? t('mcp.update')
      : conflict
        ? t('mcp.replace')
        : t('mcp.install')

  useEffect(() => {
    setReviewing(false)
    setReplace(false)
  }, [
    agent,
    client?.revision,
    conflict,
    connections.scanId,
    installing,
    checking,
  ])

  return (
    <Section
      title={t('mcp.title')}
      icon={Plug}
      aria-busy={scanning || installing === agent || checking === agent}
    >
      <SurfaceCard padding="none">
        <div className="flex flex-wrap items-center gap-3 px-4 py-3.5">
          <div className="min-w-0 flex-1 basis-64 space-y-1.5">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <StatusBadge tone={summary.tone}>{summary.label}</StatusBadge>
              {client?.config_path && (
                <div className="flex min-w-0 flex-1 basis-36 items-center gap-1">
                  <code
                    className="min-w-0 truncate rounded-md bg-accent px-1.5 py-0.5 text-xs text-muted-foreground select-text"
                    title={client.config_path}
                  >
                    {client.config_path}
                  </code>
                  <CopyButton
                    text={client.config_path}
                    label={t('mcp.configPath')}
                  />
                </div>
              )}
            </div>
            {unsaved && (
              <p className="text-xs text-muted-foreground">
                {t('mcp.savedOnly')}
              </p>
            )}
            {client?.detected && !client.executable && !scanError && (
              <p className="text-xs text-muted-foreground">
                {t('mcp.configOnly')}
              </p>
            )}
            {client && !scanError && !locations && (
              <p className="text-xs text-warning">
                {t('locations.unsupported')}
              </p>
            )}
            {client && !scanError && reason && (
              <p role="status" className="wrap-anywhere text-xs text-warning">
                {t(`locations.${reason}`)}
              </p>
            )}
            {client?.other_mcp_command && client.mcp_command && !scanError && (
              <div className="mt-2 space-y-1 wrap-anywhere text-xs text-muted-foreground select-text">
                <p>
                  {t('mcp.previousCommand', { path: client.other_mcp_command })}
                </p>
                <p>{t('mcp.currentCommand', { path: client.mcp_command })}</p>
                <p>{t('mcp.commandHint')}</p>
              </div>
            )}
            {client &&
              !scanError &&
              !client.other_mcp_command &&
              (!installed || update) &&
              (!reason || client.state === 'invalid') && (
                <p className="wrap-anywhere text-xs text-muted-foreground select-text">
                  {client.state === 'invalid'
                    ? mcpDetail(client.detail)
                    : t(client.detected ? 'mcp.immediate' : 'mcp.undetected')}
                </p>
              )}
          </div>
          <div className="flex max-w-full flex-wrap items-center gap-2">
            {installed && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={blocked}
                aria-label={t('mcp.checkForAgent', {
                  agent: cliNames[agent],
                })}
                onClick={() => void check(client)}
              >
                {checking === agent ? t('common.checking') : t('mcp.check')}
              </Button>
            )}
            {(!installed || update) && (
              <Dialog.Root
                open={reviewing && canInstall && !!reason}
                onOpenChange={setReviewing}
              >
                <Dialog.Trigger asChild>
                  <Button
                    type="button"
                    size="sm"
                    disabled={!canInstall}
                    aria-haspopup={reason ? 'dialog' : undefined}
                    aria-label={t('mcp.installForAgent', {
                      action: installLabel,
                      agent: cliNames[agent],
                    })}
                    onClick={(event) => {
                      if (reason) return
                      event.preventDefault()
                      if (client && canInstall)
                        void install(client, conflict && replace)
                    }}
                  >
                    {installing === agent || update ? (
                      <RefreshCw
                        className={installing === agent ? 'spin' : ''}
                        aria-hidden="true"
                      />
                    ) : (
                      !conflict && <Plus aria-hidden="true" />
                    )}
                    {installing === agent ? t('mcp.installing') : installLabel}
                  </Button>
                </Dialog.Trigger>
                {client && reason && (
                  <ReviewTarget
                    client={client}
                    onConfirm={() => {
                      setReviewing(false)
                      if (canInstall)
                        void install(client, conflict && replace, true)
                    }}
                  />
                )}
              </Dialog.Root>
            )}
          </div>
        </div>
        {((scanError && !scanning) ||
          conflict ||
          result?.backup_path ||
          protocol?.passed === false) && (
          <div className="space-y-2 px-4 py-2.5">
            {scanError && !scanning && (
              <div className="flex items-center justify-between gap-2">
                <p
                  role="alert"
                  className="min-w-0 wrap-anywhere text-xs text-danger select-text"
                >
                  {t('mcp.scanFailed', { message: scanError })}
                </p>
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  disabled={disabled}
                  onClick={() => void connections.scan()}
                >
                  {t('common.retry')}
                </Button>
              </div>
            )}
            {conflict && (
              <FieldLabel
                htmlFor={`mcp-replace-${agent}`}
                className="flex items-center gap-2 text-xs font-normal"
              >
                <Checkbox
                  id={`mcp-replace-${agent}`}
                  checked={replace}
                  disabled={blocked}
                  onCheckedChange={(checked) => setReplace(checked === true)}
                />
                {t('mcp.replaceHint')}
              </FieldLabel>
            )}
            {result?.backup_path && (
              <p className="wrap-anywhere text-xs text-muted-foreground">
                {t('mcp.backup')}{' '}
                <code className="font-mono">{result.backup_path}</code>
              </p>
            )}
            {protocol?.passed === false && (
              <p
                role="status"
                className="wrap-anywhere text-xs text-danger select-text"
                title={protocolDetail}
              >
                {t('mcp.protocolFailureDetail', { detail: protocolDetail })}
              </p>
            )}
          </div>
        )}
        <Collapsible.Root open={expanded} onOpenChange={setExpanded}>
          <Collapsible.Trigger asChild>
            <button
              type="button"
              className="group inset-divider flex w-full cursor-pointer items-center gap-2 px-3.5 py-3 text-left text-xs font-medium text-muted-foreground transition-interactive hover:bg-accent data-[state=open]:text-foreground"
            >
              <ChevronRight
                className="size-3.5 transition-disclosure group-data-[state=open]:rotate-90"
                aria-hidden="true"
              />
              <span className="min-w-0 flex-1">
                {t('mcp.checklistAndDiagnostics')}
              </span>
              {client && !scanError && (
                <span className="shrink-0 font-normal tabular-nums">
                  {readyCount}
                </span>
              )}
            </button>
          </Collapsible.Trigger>
          <Collapsible.Content className="inset-divider animate-collapse">
            <div className="px-3.5 py-3">
              {client ? (
                <>
                  {locations && !scanError && (
                    <div className="space-y-2 pb-3">
                      <ExecutionLocation locations={locations} />
                      <p className="text-xs text-muted-foreground">
                        {t('mcp.configPath')} ·{' '}
                        {t(`locations.${locations.target_source}`)}
                      </p>
                    </div>
                  )}
                  {items.length > 0 && (
                    <div className="pb-3">
                      <h3 className="pb-1 text-xs font-semibold text-muted-foreground">
                        {t('mcp.installationChecks')}
                      </h3>
                      <ul
                        className="divide-y divide-border"
                        aria-label={t('mcp.checklistForAgent', {
                          agent: cliNames[agent],
                        })}
                      >
                        {items.map((item) => (
                          <li
                            key={item.id}
                            className="flex items-start justify-between gap-3 py-2 last:pb-0"
                          >
                            <div className="min-w-0 flex-1 space-y-0.5">
                              <span className="font-medium">
                                {mcpItemLabel(agent, item)}
                              </span>
                              <p className="wrap-anywhere text-xs text-muted-foreground select-text">
                                {mcpDetail(item.detail)}
                              </p>
                              {item.path && (
                                <div className="flex items-start gap-1">
                                  <code className="min-w-0 pt-1 whitespace-pre-wrap wrap-anywhere font-mono text-xs text-muted-foreground select-text">
                                    {item.path}
                                  </code>
                                  <CopyButton
                                    text={item.path}
                                    label={mcpItemLabel(agent, item)}
                                  />
                                </div>
                              )}
                            </div>
                            <StatusBadge tone={checkStates[item.state].tone}>
                              {t(checkStates[item.state].label)}
                            </StatusBadge>
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                  <div
                    className={
                      items.length > 0
                        ? 'border-t border-border pt-3'
                        : undefined
                    }
                  >
                    <h3 className="pb-2 text-xs font-semibold text-muted-foreground">
                      {t('mcp.diagnostics')}
                    </h3>
                    {agent === 'claude' && (
                      <p className="mb-2 wrap-anywhere text-xs text-muted-foreground">
                        {t('mcp.claudeCodeMode')}
                      </p>
                    )}
                    <KeyValueList
                      layout="list"
                      aria-label={t('mcp.diagnostics')}
                      items={[
                        {
                          label: t('mcp.configuration'),
                          value: mcpDetail(client.detail),
                        },
                        {
                          label: t('mcp.protocol'),
                          value:
                            checking === agent ? (
                              t('common.checking')
                            ) : protocol ? (
                              <div
                                className={
                                  protocol.passed ? undefined : 'text-danger'
                                }
                              >
                                {protocol.passed
                                  ? t('mcp.passed')
                                  : t('mcp.failed')}{' '}
                                · {protocolDetail}
                                <EvidenceTime value={protocol.checked_at} />
                              </div>
                            ) : (
                              t('mcp.notCheckedYet')
                            ),
                        },
                        {
                          label: t('mcp.clientConnection'),
                          value: connection ? (
                            <>
                              {t('mcp.previouslyConnected', {
                                name: connection.event.client_name,
                                version: connection.event.client_version ?? '',
                                transport: connection.event.transport,
                              })}
                              <EvidenceTime value={connection.connected_at} />
                            </>
                          ) : (
                            t('mcp.noConnections')
                          ),
                        },
                        {
                          label: t('mcp.agentTasks'),
                          value: task ? (
                            <>
                              <StatusBadge tone={taskStateTones[task.state]}>
                                {taskStateName(task.state)}
                              </StatusBadge>
                              <EvidenceTime value={task.finished_at} />
                              <code className="block">{task.task_id}</code>
                              {task.error && (
                                <span className="text-danger">
                                  {task.error}
                                </span>
                              )}
                            </>
                          ) : (
                            t('mcp.noCompletedTasks')
                          ),
                        },
                      ]}
                    />
                  </div>
                </>
              ) : (
                <EmptyState
                  title={
                    scanning ? t('mcp.loadingChecks') : t('mcp.rescanForChecks')
                  }
                  className="p-0"
                />
              )}
            </div>
          </Collapsible.Content>
        </Collapsible.Root>
      </SurfaceCard>
    </Section>
  )
}
