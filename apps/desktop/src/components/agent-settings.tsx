import { useI18n } from '@/i18n'
import { useState } from 'react'
import { Collapsible } from 'radix-ui'
import { Info, SlidersHorizontal, Terminal, TriangleAlert } from 'lucide-react'
import type { CliConfig, CliId, CliStatus } from '@/bindings'
import { agentCliState, executableCheckDetail } from '@/lib/cli-labels'
import type { McpConnections } from '@/lib/use-mcp-connections'
import { AgentMcpConnection } from '@/components/agent-mcp-connection'
import { ExecutionLocation } from '@/components/agent-locations'
import { AgentModelSettings } from '@/components/agent-model-settings'
import { AgentExecutablePicker } from '@/components/agent-executable-picker'
import { Section } from '@/components/shared/section'
import { SurfaceCard } from '@/components/shared/surface-card'
import { SettingRow } from '@/components/shared/setting-row'
import { SegmentedControl } from '@/components/shared/segmented-control'
import { Field, FieldLabel } from '@/components/ui/field'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import { cn } from '@/lib/utils'

export function AgentSettings({
  agent,
  status,
  connections,
  disabled,
  onAgentChange,
}: {
  agent: CliConfig
  status?: CliStatus
  connections: McpConnections
  disabled: boolean
  onAgentChange: (id: CliId, patch: Partial<CliConfig>) => void
}) {
  const { t } = useI18n()
  const [verifiedExecutable, setVerifiedExecutable] = useState<{
    executable: string
    resolvedPath: string
    status?: CliStatus
  } | null>(null)
  const cli = agentCliState(agent, status)
  const locations = connections.clients.find(
    (item) => item.id === agent.id,
  )?.locations
  const statusMatches = status?.config.executable === agent.executable
  const verifiedPath =
    verifiedExecutable?.executable === agent.executable &&
    (!statusMatches || verifiedExecutable.status === status)
      ? verifiedExecutable.resolvedPath
      : null
  const path = verifiedPath ?? (statusMatches ? status.resolved_path : null)
  const issue =
    !statusMatches || (agent.enabled && !status.config.enabled)
      ? t('agent.saveToCheck')
      : !path
        ? t('executables.notFound')
        : !verifiedPath && cli.tone === 'danger'
          ? executableCheckDetail(status.detail)
          : null
  return (
    <div className="space-y-6">
      <Section title={t('agent.executionSettings')} icon={Terminal}>
        <SurfaceCard padding="none">
          <AgentExecutablePicker
            cliId={agent.id}
            executable={agent.executable}
            disabled={disabled || connections.scanning}
            resolvedPath={path}
            onEnvironmentChanged={connections.syncEnvironment}
            issue={
              issue && (
                <p
                  className={cn(
                    'select-text',
                    cli.tone === 'danger' ? 'text-danger' : 'text-warning',
                  )}
                >
                  {issue}
                </p>
              )
            }
            onSelect={(value, resolvedPath) => {
              setVerifiedExecutable({ executable: value, resolvedPath, status })
              onAgentChange(agent.id, { executable: value })
            }}
          />
          {locations?.review_reason && !connections.scanError && (
            <div className="px-3.5 py-2.5">
              <ExecutionLocation locations={locations} />
            </div>
          )}
          <SettingRow
            title={t('agent.permissions')}
            description={t(
              agent.id === 'hermes'
                ? 'agent.hermesPermissionHint'
                : agent.id === 'codex' && agent.permission === 'read_only'
                  ? 'agent.codexReadOnly'
                  : 'agent.permissionHint',
            )}
            responsive
          >
            {(descriptionId) => (
              <SegmentedControl<CliConfig['permission']>
                label={t('agent.permissions')}
                describedBy={descriptionId}
                disabled={disabled}
                value={agent.permission}
                onChange={(permission) =>
                  onAgentChange(agent.id, { permission })
                }
                options={[
                  {
                    id: 'read_only',
                    label: t('agent.readOnly'),
                    disabled: agent.id === 'hermes',
                  },
                  { id: 'allow_edits', label: t('agent.allowEdits') },
                ]}
              />
            )}
          </SettingRow>
          <SettingRow
            title={t('agent.approval')}
            htmlFor="interactive-approval"
            description={
              status?.capabilities.interactive_approval
                ? [
                    t('agent.approvalHint'),
                    agent.id === 'antigravity' && t('agent.acpApproval'),
                  ]
                    .filter(Boolean)
                    .join(' ')
                : t('agent.noApproval')
            }
          >
            {(descriptionId) => (
              <Switch
                id="interactive-approval"
                checked={agent.interactive_approval}
                disabled={
                  disabled || !status?.capabilities.interactive_approval
                }
                aria-describedby={descriptionId}
                onCheckedChange={(interactive_approval) =>
                  onAgentChange(agent.id, { interactive_approval })
                }
              />
            )}
          </SettingRow>
          {agent.id === 'codex' && (
            <Collapsible.Root
              open={agent.permission === 'allow_edits'}
              className="empty:hidden"
            >
              <Collapsible.Content
                className="animate-collapse bg-accent"
                inert={agent.permission === 'read_only'}
              >
                <SettingRow
                  title={t('agent.codexNetworkAccess')}
                  htmlFor="codex-network-access"
                  description={t('agent.codexNetworkHint')}
                >
                  {(descriptionId) => (
                    <Switch
                      id="codex-network-access"
                      checked={agent.codex_sandbox?.network_access ?? false}
                      disabled={disabled}
                      aria-describedby={descriptionId}
                      onCheckedChange={(network_access) =>
                        onAgentChange(agent.id, {
                          codex_sandbox: {
                            writable_roots:
                              agent.codex_sandbox?.writable_roots ?? [],
                            network_access,
                          },
                        })
                      }
                    />
                  )}
                </SettingRow>
                <div className="inset-divider px-3.5 py-3">
                  <Field className="gap-2">
                    <FieldLabel htmlFor="codex-writable-roots">
                      {t('agent.codexWritableRoots')}
                    </FieldLabel>
                    <p
                      id="codex-writable-roots-description"
                      className="text-xs text-muted-foreground"
                    >
                      {t('agent.codexWritableRootsHint')}
                    </p>
                    <Textarea
                      id="codex-writable-roots"
                      rows={3}
                      spellCheck={false}
                      disabled={disabled}
                      aria-describedby="codex-writable-roots-description"
                      value={(agent.codex_sandbox?.writable_roots ?? []).join(
                        '\n',
                      )}
                      onChange={(event) =>
                        onAgentChange(agent.id, {
                          codex_sandbox: {
                            network_access:
                              agent.codex_sandbox?.network_access ?? false,
                            writable_roots: event.target.value.split('\n'),
                          },
                        })
                      }
                      placeholder={t('agent.codexWritableRootsPlaceholder')}
                      className="resize-y font-mono text-xs leading-relaxed"
                    />
                  </Field>
                </div>
              </Collapsible.Content>
            </Collapsible.Root>
          )}
        </SurfaceCard>
        {agent.id === 'hermes' ? (
          <p className="mt-2 flex items-start gap-1.5 px-1 text-xs text-warning">
            <TriangleAlert
              className="mt-0.5 size-3.5 shrink-0"
              aria-hidden="true"
            />
            {t('agent.hermesPermissions')}
          </p>
        ) : agent.id === 'codex' || agent.id === 'deepseek' ? (
          <p className="mt-2 flex items-start gap-1.5 px-1 text-xs text-muted-foreground">
            <Info aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
            {t(
              agent.id === 'codex'
                ? 'agent.codexApprovalHint'
                : 'agent.harnessProfiles',
            )}
          </p>
        ) : null}
      </Section>
      <Section title={t('models.title')} icon={SlidersHorizontal}>
        <SurfaceCard padding="none">
          <AgentModelSettings
            key={JSON.stringify([
              agent.id,
              agent.executable,
              path,
              connections.scanId,
            ])}
            agent={agent}
            capabilities={status?.capabilities}
            executableFound={!!path}
            disabled={disabled || connections.scanning}
            onEnvironmentChanged={connections.syncEnvironment}
            onChange={(patch) => onAgentChange(agent.id, patch)}
          />
        </SurfaceCard>
      </Section>
      <AgentMcpConnection
        agent={agent.id}
        connections={connections}
        disabled={disabled}
        unsaved={!statusMatches}
      />
    </div>
  )
}
