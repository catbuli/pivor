import { useI18n } from '@/i18n'
import { useState } from 'react'
import { Collapsible } from 'radix-ui'
import {
  SlidersHorizontal,
  Terminal,
  TriangleAlert,
  UserRound,
} from 'lucide-react'
import { api } from '@/api'
import type { CliConfig, CliId, CliStatus } from '@/bindings'
import {
  approvalChannel,
  cliAccountAuth,
  cliState,
  executableCheckDetail,
} from '@/lib/cli-labels'
import type { McpConnections } from '@/lib/use-mcp-connections'
import { modelCatalogKey } from '@/lib/model-selection'
import { McpConnection } from '@/pages/cli/mcp-connection'
import { ExecutionLocation } from '@/pages/cli/locations'
import { ModelSettings, ZcodeModelSettings } from '@/pages/cli/model-settings'
import { ExecutablePicker } from '@/pages/cli/executable-picker'
import { ZcodeAccount } from '@/pages/cli/zcode-account'
import type { useCliLogin } from './use-cli-login'
import { Section } from '@/components/shared/section'
import { HelpTooltip } from '@/components/shared/help-tooltip'
import { SurfaceCard } from '@/ui/components/surface-card'
import { SettingRow } from '@/components/shared/setting-row'
import { SegmentedControl } from '@/ui/components/segmented-control'
import { Field, FieldLabel } from '@/ui/components/field'
import { Switch } from '@/ui/components/switch'
import { Textarea } from '@/ui/components/textarea'
import { cn } from '@/lib/utils'

export function CliPage({
  cli,
  status,
  connections,
  disabled,
  login,
  onCliChange,
}: {
  cli: CliConfig
  status?: CliStatus
  connections: McpConnections
  disabled: boolean
  login: ReturnType<typeof useCliLogin>
  onCliChange: (id: CliId, patch: Partial<CliConfig>) => void
}) {
  const { t } = useI18n()
  const supportsApproval = status?.capabilities.interactive_approval
  const channel = approvalChannel(cli, status)
  const [verifiedExecutable, setVerifiedExecutable] = useState<{
    executable: string
    resolvedPath: string
    status?: CliStatus
  } | null>(null)
  const state = cliState(cli, status)
  const locations = connections.clients.find(
    (item) => item.id === cli.id,
  )?.locations
  const statusMatches = status?.config.executable === cli.executable
  const verifiedPath =
    verifiedExecutable?.executable === cli.executable &&
    (!statusMatches || verifiedExecutable.status === status)
      ? verifiedExecutable.resolvedPath
      : null
  const path = verifiedPath ?? (statusMatches ? status.resolved_path : null)
  const loginPath =
    cli.enabled &&
    statusMatches &&
    status.config.enabled &&
    status.startup_verified &&
    status.resolved_path === path
      ? path
      : null
  const issue =
    !statusMatches || (cli.enabled && !status.config.enabled)
      ? t('cli.saveToCheck')
      : !path
        ? t('executables.notFound')
        : !verifiedPath && state.tone === 'danger'
          ? executableCheckDetail(status.detail)
          : null
  return (
    <div className="space-y-6">
      <Section
        title={t('cli.executionSettings')}
        icon={Terminal}
        hint={
          cli.id === 'deepseek' &&
          t(
            channel === 'acp'
              ? 'cli.harnessProfilesAcp'
              : 'cli.harnessProfiles',
          )
        }
      >
        <SurfaceCard padding="none">
          <ExecutablePicker
            cliId={cli.id}
            executable={cli.executable}
            disabled={disabled || connections.scanning}
            resolvedPath={path}
            bundledApp={statusMatches ? status.bundled_app : null}
            onEnvironmentChanged={connections.syncEnvironment}
            issue={
              issue && (
                <p
                  className={cn(
                    'select-text',
                    state.tone === 'danger' ? 'text-danger' : 'text-warning',
                  )}
                >
                  {issue}
                </p>
              )
            }
            onSelect={(value, resolvedPath) => {
              setVerifiedExecutable({ executable: value, resolvedPath, status })
              onCliChange(cli.id, { executable: value })
            }}
          />
          {locations?.review_reason && !connections.scanError && (
            <div className="px-3.5 py-2.5">
              <ExecutionLocation locations={locations} />
            </div>
          )}
          <SettingRow
            title={t('cli.permissions')}
            description={t('cli.permissionHint')}
            hint={
              cli.id === 'hermes'
                ? t('cli.hermesPermissionHint')
                : cli.id === 'codex' && t('cli.codexReadOnly')
            }
            responsive
          >
            {(descriptionId) => (
              <SegmentedControl<CliConfig['permission']>
                label={t('cli.permissions')}
                describedBy={descriptionId}
                disabled={disabled}
                value={cli.permission}
                onChange={(permission) => onCliChange(cli.id, { permission })}
                options={[
                  {
                    id: 'read_only',
                    label: t('cli.readOnly'),
                    disabled: cli.id === 'hermes',
                  },
                  { id: 'allow_edits', label: t('cli.allowEdits') },
                ]}
              />
            )}
          </SettingRow>
          <SettingRow
            title={t('cli.approval')}
            htmlFor="interactive-approval"
            className="items-start"
            description={
              supportsApproval ? (
                <>
                  <p>{t('cli.approvalDescription')}</p>
                  {channel && (
                    <p>
                      {t(
                        channel === 'acp'
                          ? 'cli.deepseekChannelAcp'
                          : 'cli.deepseekChannelHeadless',
                      )}
                    </p>
                  )}
                </>
              ) : (
                t('cli.noApproval')
              )
            }
            hint={
              supportsApproval &&
              [
                t('cli.approvalHint'),
                cli.id === 'deepseek' && t('cli.deepseekApprovalModes'),
                cli.id === 'deepseek' && t('cli.deepseekApprovalResume'),
                cli.id === 'antigravity' && t('cli.acpApproval'),
                cli.id === 'codex' && t('cli.codexApprovalHint'),
              ]
                .filter(Boolean)
                .join(' ')
            }
          >
            {(descriptionId) => (
              <Switch
                id="interactive-approval"
                className="mt-0.5"
                checked={cli.interactive_approval}
                disabled={disabled || !supportsApproval}
                aria-describedby={descriptionId}
                onCheckedChange={(interactive_approval) =>
                  onCliChange(cli.id, { interactive_approval })
                }
              />
            )}
          </SettingRow>
          {cli.id === 'codex' && (
            <Collapsible.Root asChild open={cli.permission === 'allow_edits'}>
              <Collapsible.Content
                className="animate-collapse"
                inert={cli.permission === 'read_only'}
              >
                <SettingRow
                  title={t('cli.codexNetworkAccess')}
                  htmlFor="codex-network-access"
                  className="items-start"
                  description={t('cli.codexNetworkDescription')}
                  hint={t('cli.codexNetworkHint')}
                >
                  {(descriptionId) => (
                    <Switch
                      id="codex-network-access"
                      className="mt-0.5"
                      checked={cli.codex_sandbox?.network_access ?? false}
                      disabled={disabled}
                      aria-describedby={descriptionId}
                      onCheckedChange={(network_access) =>
                        onCliChange(cli.id, {
                          codex_sandbox: {
                            writable_roots:
                              cli.codex_sandbox?.writable_roots ?? [],
                            network_access,
                          },
                        })
                      }
                    />
                  )}
                </SettingRow>
                <div className="inset-divider px-3.5 py-3">
                  <Field className="gap-2">
                    <div className="inline-flex items-center gap-1.5">
                      <FieldLabel htmlFor="codex-writable-roots">
                        {t('cli.codexWritableRoots')}
                      </FieldLabel>
                      <HelpTooltip content={t('cli.codexWritableRootsHint')} />
                    </div>
                    <p
                      id="codex-writable-roots-description"
                      className="text-xs text-muted-foreground"
                    >
                      {t('cli.codexWritableRootsDescription')}
                    </p>
                    <Textarea
                      id="codex-writable-roots"
                      rows={3}
                      spellCheck={false}
                      disabled={disabled}
                      aria-describedby="codex-writable-roots-description"
                      value={(cli.codex_sandbox?.writable_roots ?? []).join(
                        '\n',
                      )}
                      onChange={(event) =>
                        onCliChange(cli.id, {
                          codex_sandbox: {
                            network_access:
                              cli.codex_sandbox?.network_access ?? false,
                            writable_roots: event.target.value.split('\n'),
                          },
                        })
                      }
                      placeholder={t('cli.codexWritableRootsPlaceholder')}
                      className="resize-y font-mono text-xs leading-relaxed"
                    />
                  </Field>
                </div>
              </Collapsible.Content>
            </Collapsible.Root>
          )}
        </SurfaceCard>
        {cli.id === 'hermes' && (
          <p className="mt-2 flex items-start gap-1.5 px-1 text-xs text-warning">
            <TriangleAlert
              className="mt-0.5 size-3.5 shrink-0"
              aria-hidden="true"
            />
            {t('cli.hermesPermissions')}
          </p>
        )}
      </Section>
      {cliAccountAuth(cli, status) === 'zcode_coding_plan' && api.native && (
        <Section
          id="zcode-account"
          title={t('zcode.accountLogin')}
          icon={UserRound}
          tabIndex={-1}
        >
          <ZcodeAccount
            path={loginPath}
            disabled={disabled || connections.scanning}
            login={login}
          />
        </Section>
      )}
      <Section title={t('models.title')} icon={SlidersHorizontal}>
        <SurfaceCard padding="none">
          {cli.id === 'zcode' ? (
            <ZcodeModelSettings
              cli={cli}
              disabled={disabled}
              onChange={(patch) => onCliChange(cli.id, patch)}
            />
          ) : (
            <ModelSettings
              key={modelCatalogKey(cli.id, cli.executable, path)}
              cli={cli}
              capabilities={status?.capabilities}
              resolvedPath={path}
              disabled={disabled || connections.scanning}
              onEnvironmentChanged={connections.syncEnvironment}
              onChange={(patch) => onCliChange(cli.id, patch)}
            />
          )}
        </SurfaceCard>
      </Section>
      <McpConnection
        cli={cli.id}
        connections={connections}
        disabled={disabled}
        unsaved={!statusMatches}
      />
    </div>
  )
}
