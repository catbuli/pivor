import { FolderLock } from 'lucide-react'
import { useI18n } from '@/i18n'
import { EmptyState } from '@/components/shared/empty-state'
import { Section } from '@/components/shared/section'
import { SettingRow } from '@/components/shared/setting-row'
import { SurfaceCard } from '@/components/shared/surface-card'
import { Field, FieldLabel } from '@/components/ui/field'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'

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
          description={t('workspaces.restrictHint')}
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
              <FieldLabel htmlFor="workspaces">
                {t('workspaces.allowed')}
              </FieldLabel>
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
