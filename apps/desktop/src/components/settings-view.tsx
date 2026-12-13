import { useI18n } from '@/i18n'
import type { ReactNode } from 'react'
import { Tabs } from 'radix-ui'
import { HardDrive, Info, Server, Settings2, Braces } from 'lucide-react'
import type { Snapshot } from '@/api'
import type { ServiceStart, Settings } from '@/bindings'
import { ServiceSettings } from '@/components/service-settings'
import { AboutSettings } from '@/components/about-settings'
import { PreferenceSettings } from '@/components/preference-settings'
import { TaskSettings } from '@/components/task-settings'
import { CopyButton } from '@/components/shared/copy-button'
import { Section } from '@/components/shared/section'
import { SegmentedControl } from '@/components/shared/segmented-control'
import { SurfaceCard } from '@/components/shared/surface-card'
import { hasUpdateNotice, useClientUpdates } from '@/lib/client-updates'

export type SettingsTab = 'preferences' | 'tasks' | 'service' | 'about'

const tabs = [
  { id: 'preferences', icon: Settings2, label: 'settings.preferences' },
  { id: 'tasks', icon: HardDrive, label: 'settings.tasks' },
  { id: 'service', icon: Server, label: 'settings.serviceAndConnections' },
  { id: 'about', icon: Info, label: 'settings.about' },
] as const

export function SettingsView({
  tab,
  snapshot,
  settings,
  disabled,
  invalidWorkspace,
  refreshKey,
  placeholder,
  onTabChange,
  onChange,
  onChanged,
  onStart,
}: {
  tab: SettingsTab
  snapshot: Snapshot | null
  settings: Settings | null
  disabled: boolean
  invalidWorkspace: boolean
  refreshKey: number
  placeholder: ReactNode
  onTabChange: (tab: SettingsTab) => void
  onChange: (patch: Partial<Settings>) => void
  onChanged: () => void
  onStart: (result?: ServiceStart) => Promise<void>
}) {
  const { t } = useI18n()
  const updateState = useClientUpdates()
  const mcpConfig = snapshot
    ? JSON.stringify(
        {
          mcpServers: {
            pivor: {
              command: snapshot.cli_path,
              args: ['--data-dir', snapshot.health.data_dir, 'mcp'],
            },
          },
        },
        null,
        2,
      )
    : ''

  return (
    <Tabs.Root
      value={tab}
      onValueChange={(value) => onTabChange(value as SettingsTab)}
      className="flex flex-col gap-4"
    >
      <div className="@container sticky top-0 z-10 -mt-2 overflow-x-auto bg-background py-2">
        <SegmentedControl
          label={t('settings.categories')}
          kind="tabs"
          className="h-9 overflow-clip [&_[data-segment]]:gap-1.5 @md:[&_[data-segment]]:px-3"
          options={tabs.map(({ id, label, icon: Icon }) => ({
            id,
            label: (
              <>
                <Icon className="size-4 @max-xl:hidden" aria-hidden="true" />
                <span className="@max-md:hidden">{t(label)}</span>
                <span className="@md:hidden">
                  {t(id === 'about' ? label : `settings.short.${id}`)}
                </span>
                {id === 'about' && hasUpdateNotice(updateState) && (
                  <span className="size-1.5 rounded-full bg-danger">
                    <span className="sr-only">{t('updates.available')}</span>
                  </span>
                )}
              </>
            ),
          }))}
        />
      </div>
      <Tabs.Content value="preferences">
        <PreferenceSettings
          settings={settings}
          disabled={disabled}
          onNotificationsChange={(notifications_enabled) =>
            onChange({ notifications_enabled })
          }
        />
      </Tabs.Content>
      <Tabs.Content value="tasks">
        {settings ? (
          <TaskSettings
            settings={settings}
            disabled={disabled}
            invalidWorkspace={invalidWorkspace}
            refreshKey={refreshKey}
            onChange={onChange}
            onHistoryChanged={onChanged}
          />
        ) : (
          placeholder
        )}
      </Tabs.Content>
      <Tabs.Content value="service" className="space-y-6">
        <ServiceSettings
          refreshKey={refreshKey}
          onChanged={onChanged}
          onStart={onStart}
        />
        {snapshot && !disabled && (
          <Section
            icon={Braces}
            title={t('settings.mcpConfiguration')}
            actions={
              <CopyButton
                text={mcpConfig}
                label={t('settings.mcpConnectionConfiguration')}
                variant="text"
              />
            }
          >
            <SurfaceCard>
              <pre
                className="whitespace-pre-wrap wrap-anywhere font-mono text-xs leading-relaxed tabular-nums"
                tabIndex={0}
                aria-label={t('settings.mcpConnectionConfiguration')}
              >
                {mcpConfig}
              </pre>
            </SurfaceCard>
          </Section>
        )}
      </Tabs.Content>
      <Tabs.Content value="about">
        <AboutSettings />
      </Tabs.Content>
    </Tabs.Root>
  )
}
