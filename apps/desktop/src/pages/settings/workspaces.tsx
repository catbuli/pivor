import { FolderLock } from 'lucide-react'
import { useI18n } from '@/i18n'
import { EmptyState } from '@/ui/components/empty-state'
import { Section } from '@/components/shared/section'
import { SettingRow } from '@/components/shared/setting-row'
import { HelpTooltip } from '@/components/shared/help-tooltip'
import { SurfaceCard } from '@/ui/components/surface-card'
import { Field, FieldLabel } from '@/ui/components/field'
import { Switch } from '@/ui/components/switch'
import { Textarea } from '@/ui/components/textarea'

export function WorkspaceSettings({
  restricted,
  invalid,
  workspaces,
  onRestrictedChange,
  onWorkspacesChange,
}: {
  restricted: boolean
  invalid: boolean
  workspaces: string[]
  onRestrictedChange: (restricted: boolean) => void
  onWorkspacesChange: (workspaces: string[]) => void
}) {
  const { t } = useI18n()
  return (
    <Section icon={FolderLock} title={t('workspaces.title')}>
      <SurfaceCard padding="none">
        <SettingRow
          title={t('workspaces.restrict')}
          htmlFor="restrict-workspaces"
          description={t('workspaces.restrictDescription')}
          hint={t('workspaces.restrictHint')}
        >
          {(descriptionId) => (
            <Switch
              id="restrict-workspaces"
              checked={restricted}
              onCheckedChange={onRestrictedChange}
              aria-describedby={descriptionId}
            />
          )}
        </SettingRow>
        {restricted && (
          <div className="p-3.5">
            <Field className="gap-2">
              <div className="inline-flex items-center gap-1.5">
                <FieldLabel htmlFor="workspaces">
                  {t('workspaces.allowed')}
                </FieldLabel>
                <HelpTooltip content={t('workspaces.allowedHint')} />
              </div>
              <Textarea
                id="workspaces"
                aria-invalid={invalid}
                aria-describedby={invalid ? 'workspaces-error' : undefined}
                rows={5}
                spellCheck={false}
                value={workspaces.join('\n')}
                onChange={(event) =>
                  onWorkspacesChange(event.target.value.split('\n'))
                }
                placeholder="/Users/you/Projects/my-project"
                className="min-h-28 resize-y font-mono text-xs leading-relaxed"
              />
              {invalid && (
                <p id="workspaces-error" className="text-xs text-danger">
                  {t('workspaces.invalidHint')}
                </p>
              )}
            </Field>
            {!workspaces.some((path) => path.trim()) && (
              <EmptyState
                title={t('workspaces.emptyWarning')}
                className="px-0 pb-0 text-warning"
              />
            )}
          </div>
        )}
      </SurfaceCard>
    </Section>
  )
}
