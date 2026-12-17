import { useState } from 'react'
import { Bell, Monitor, RefreshCw, Check } from 'lucide-react'
import { ToggleGroup } from 'radix-ui'
import { locales, useI18n, type Locale } from '@/i18n'
import { api, errorMessage } from '@/api'
import type { Settings } from '@/bindings'
import { useTheme, type Theme } from '@/lib/theme'
import { useToast } from '@/lib/use-toast'
import { setAutoCheckUpdates, useClientUpdates } from '@/lib/client-updates'
import { Section } from '@/components/shared/section'
import { SettingRow } from '@/components/shared/setting-row'
import { SurfaceCard } from '@/ui/components/surface-card'
import { Button } from '@/ui/components/button'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import { Switch } from '@/ui/components/switch'

const themes = ['system', 'light', 'dark'] as const

function AppearancePicker({ descriptionId }: { descriptionId?: string }) {
  const { t } = useI18n()
  const { theme, setTheme } = useTheme()

  return (
    <ToggleGroup.Root
      type="single"
      className="grid w-84 max-w-full grid-cols-3 gap-3"
      aria-label={t('preferences.appearance')}
      aria-describedby={descriptionId}
      value={theme}
      onValueChange={(value) => {
        if (value) setTheme(value as Theme)
      }}
    >
      {themes.map((id) => (
        <ToggleGroup.Item
          key={id}
          value={id}
          className="theme-choice group flex min-w-0 cursor-pointer flex-col items-center gap-2 rounded-lg text-xs text-muted-foreground outline-offset-4 transition-interactive hover:text-foreground data-[state=on]:font-medium data-[state=on]:text-foreground"
        >
          <span
            aria-hidden="true"
            className="theme-preview"
            data-appearance={id}
          >
            {id !== 'dark' && <span className="theme-window" />}
            {id !== 'light' && <span className="theme-window theme-night" />}
            <span className="theme-check grid size-4 place-items-center rounded-full bg-brand text-surface">
              <Check className="size-3" strokeWidth={3} />
            </span>
          </span>
          {t(`preferences.${id}`)}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  )
}

export function PreferenceSettings({
  settings,
  disabled,
  onNotificationsChange,
}: {
  settings: Settings | null
  disabled: boolean
  onNotificationsChange: (enabled: boolean) => void
}) {
  const { locale, setLocale, t } = useI18n()
  const [testing, setTesting] = useState(false)
  const notify = useToast()
  const { autoCheck } = useClientUpdates()
  const testNotification = async () => {
    setTesting(true)
    try {
      await api.testNotification()
      notify({
        tone: 'success',
        message: () => t('service.notificationRequested'),
      })
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
    } finally {
      setTesting(false)
    }
  }

  return (
    <div className="space-y-6">
      <Section icon={Monitor} title={t('preferences.appearanceAndLanguage')}>
        <SurfaceCard padding="none">
          <SettingRow
            title={t('preferences.appearance')}
            description={t('preferences.appearanceHint')}
            className="py-4"
            responsive="wide"
          >
            {(descriptionId) => (
              <AppearancePicker descriptionId={descriptionId} />
            )}
          </SettingRow>
          <SettingRow
            title={t('preferences.language')}
            htmlFor="interface-language"
            description={t('preferences.languageHint')}
            responsive
          >
            {(descriptionId) => (
              <div className="w-48 max-w-full">
                <NativeSelect
                  id="interface-language"
                  value={locale}
                  aria-describedby={descriptionId}
                  onChange={(event) => setLocale(event.target.value as Locale)}
                >
                  {locales.map((item) => (
                    <NativeSelectOption key={item.id} value={item.id}>
                      {item.label}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
              </div>
            )}
          </SettingRow>
        </SurfaceCard>
      </Section>
      <Section icon={RefreshCw} title={t('preferences.updates')}>
        <SurfaceCard padding="none">
          <SettingRow
            title={t('preferences.autoCheckUpdates')}
            htmlFor="auto-check-updates"
            description={t('preferences.autoCheckUpdatesDescription')}
            hint={t('preferences.autoCheckUpdatesHint')}
          >
            {(descriptionId) => (
              <Switch
                id="auto-check-updates"
                aria-describedby={descriptionId}
                checked={autoCheck}
                onCheckedChange={setAutoCheckUpdates}
              />
            )}
          </SettingRow>
        </SurfaceCard>
      </Section>
      <Section icon={Bell} title={t('service.notifications')}>
        <SurfaceCard padding="none">
          <SettingRow
            title={t('service.taskNotifications')}
            htmlFor="task-notifications"
            description={t('service.notificationsHint')}
            responsive
          >
            {(descriptionId) => (
              <>
                <Button
                  type="button"
                  size="sm"
                  preset="outline"
                  disabled={!api.native || testing}
                  onClick={() => void testNotification()}
                >
                  <Bell />
                  {t('service.testNotification')}
                </Button>
                <Switch
                  id="task-notifications"
                  aria-describedby={descriptionId}
                  checked={settings?.notifications_enabled ?? false}
                  disabled={!api.native || disabled || !settings}
                  onCheckedChange={onNotificationsChange}
                />
              </>
            )}
          </SettingRow>
        </SurfaceCard>
      </Section>
    </div>
  )
}
