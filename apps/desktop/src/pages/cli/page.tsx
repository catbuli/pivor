import { useI18n } from '@/i18n'
import { useState } from 'react'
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
import { hasApprovalModes } from '@/lib/cli-permissions'
import { modelCatalogKey } from '@/lib/model-selection'
import { McpConnection } from '@/pages/cli/mcp-connection'
import { ExecutionLocation } from '@/pages/cli/locations'
import { ModelSettings, ZcodeModelSettings } from '@/pages/cli/model-settings'
import { ExecutablePicker } from '@/pages/cli/executable-picker'
import { ZcodeAccount } from '@/pages/cli/zcode-account'
import { ApprovalModeSetting } from './approval-mode'
import { SandboxSettings } from './sandbox-settings'
import type { useCliLogin } from './use-cli-login'
import { Section } from '@/components/shared/section'
import { SurfaceCard } from '@/ui/components/surface-card'
import { SettingRow } from '@/components/shared/setting-row'
import { SegmentedControl } from '@/ui/components/segmented-control'
import { Switch } from '@/ui/components/switch'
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
          {hasApprovalModes(cli.id) ? (
            <>
              <ApprovalModeSetting
                cli={cli}
                capabilities={status?.capabilities}
                disabled={disabled}
                onChange={(patch) => onCliChange(cli.id, patch)}
              />
              <SandboxSettings
                cli={cli}
                disabled={disabled}
                onChange={(patch) => onCliChange(cli.id, patch)}
              />
            </>
          ) : (
            <SettingRow
              title={t('cli.approval')}
              htmlFor="interactive-approval"
              className="items-start"
              description={
                supportsApproval
                  ? t(
                      cli.id === 'zcode'
                        ? 'cli.zcodeApprovalDescription'
                        : 'cli.approvalDescription',
                    )
                  : t('cli.noApproval')
              }
              hint={supportsApproval && t('cli.approvalHint')}
            >
              {(descriptionId) => (
                <Switch
                  id="interactive-approval"
                  className="mt-0.5"
                  checked={cli.interactive_approval ?? false}
                  disabled={disabled || !supportsApproval}
                  aria-describedby={descriptionId}
                  onCheckedChange={(interactive_approval) =>
                    onCliChange(cli.id, { interactive_approval })
                  }
                />
              )}
            </SettingRow>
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
