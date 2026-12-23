import { useState } from 'react'
import { Dialog } from 'radix-ui'
import type {
  CliConfig,
  CliId,
  CliStatus,
  ContextSummaryConfig,
} from '@/bindings'
import { ContentDialog } from '@/components/shared/content-dialog'
import { SettingRow } from '@/components/shared/setting-row'
import { useI18n } from '@/i18n'
import { cliIds, cliNames } from '@/lib/cli-labels'
import { modelCatalogKey } from '@/lib/model-selection'
import { ModelSettings, ZcodeModelSettings } from '@/pages/cli/model-settings'
import { Button } from '@/ui/components/button'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import { SurfaceCard } from '@/ui/components/surface-card'

export function supportsContextSummary(id: CliId, status?: CliStatus) {
  return id !== 'hermes' && status?.capabilities.cancellation !== false
}

export function ContextSummaryEditor({
  initial,
  clis,
  cliStatuses,
  disabled,
  onEnvironmentChanged,
  onClose,
  onCloseAutoFocus,
  onSubmit,
}: {
  initial: ContextSummaryConfig
  clis: CliConfig[]
  cliStatuses: CliStatus[]
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onClose: () => void
  onCloseAutoFocus: () => void
  onSubmit: (summary: ContextSummaryConfig) => string | undefined
}) {
  const { t } = useI18n()
  const [draft, setDraft] = useState(initial)
  const [error, setError] = useState('')
  const [effortPending, setEffortPending] = useState(false)
  const cli = clis.find(({ id }) => id === draft.cli_id)
  const status = cliStatuses.find(({ config }) => config.id === draft.cli_id)
  const currentStatus =
    status?.config.executable === cli?.executable ? status : undefined
  const supported = !!cli && supportsContextSummary(cli.id, status)
  const changeCli = (cliId: CliId | null) => {
    setError('')
    setDraft((current) => ({
      enabled: cliId !== null && current.enabled,
      cli_id: cliId,
      model: null,
      reasoning_effort: null,
    }))
  }
  const changeModel = ({ model, reasoning_effort }: Partial<CliConfig>) =>
    setDraft((current) => ({
      ...current,
      ...(model !== undefined && { model }),
      ...(reasoning_effort !== undefined && { reasoning_effort }),
    }))
  const modelProps = cli && {
    cli: {
      ...cli,
      model: draft.model,
      reasoning_effort: draft.reasoning_effort,
    },
    disabled,
    defaultLabel: t('agents.followCli'),
    idPrefix: 'context-summary-',
    onChange: changeModel,
  }
  const submit = () => {
    const submitError = onSubmit({
      ...draft,
      enabled: draft.enabled && supported,
      model: draft.model?.trim() || null,
      reasoning_effort: draft.reasoning_effort?.trim() || null,
    })
    if (submitError) setError(submitError)
  }

  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <ContentDialog
        title={t('contextSummary.editTitle')}
        description={t('contextSummary.dataSharingHint')}
        className="h-auto max-h-[88vh] max-w-2xl"
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          onCloseAutoFocus()
        }}
      >
        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain border-y border-border">
          <div className="space-y-4 p-5">
            <SurfaceCard padding="none">
              <SettingRow
                title={t('contextSummary.executor')}
                htmlFor="context-summary-cli"
                responsive
              >
                <div className="w-48 max-w-full sm:w-64">
                  <NativeSelect
                    id="context-summary-cli"
                    value={draft.cli_id ?? ''}
                    disabled={disabled}
                    onChange={(event) =>
                      changeCli((event.target.value || null) as CliId | null)
                    }
                  >
                    <NativeSelectOption value="">
                      {t('contextSummary.unbound')}
                    </NativeSelectOption>
                    {cliIds.map((id) => {
                      const candidate = clis.find((item) => item.id === id)
                      const candidateStatus = cliStatuses.find(
                        (item) => item.config.id === id,
                      )
                      const selectable =
                        candidate?.enabled &&
                        candidateStatus?.available &&
                        candidate.executable ===
                          candidateStatus.config.executable &&
                        supportsContextSummary(id, candidateStatus)
                      if (!selectable && id !== draft.cli_id) return null
                      return (
                        <NativeSelectOption
                          key={id}
                          value={id}
                          disabled={!selectable}
                        >
                          {cliNames[id]}
                        </NativeSelectOption>
                      )
                    })}
                  </NativeSelect>
                </div>
              </SettingRow>
            </SurfaceCard>
            {supported && modelProps && (
              <SurfaceCard padding="none">
                {cli.id === 'zcode' ? (
                  <ZcodeModelSettings
                    {...modelProps}
                    interactiveApproval={false}
                  />
                ) : (
                  <ModelSettings
                    key={modelCatalogKey(
                      cli.id,
                      cli.executable,
                      currentStatus?.resolved_path ?? null,
                    )}
                    {...modelProps}
                    capabilities={currentStatus?.capabilities}
                    resolvedPath={currentStatus?.resolved_path ?? null}
                    fallbackModel={cli.model}
                    fallbackReasoningEffort={cli.reasoning_effort}
                    onEnvironmentChanged={onEnvironmentChanged}
                    onPendingEffortChange={setEffortPending}
                  />
                )}
              </SurfaceCard>
            )}
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 px-5 py-3.5">
          <div className="min-w-0 flex-1 text-xs text-danger" role="alert">
            {error}
          </div>
          <div className="flex shrink-0 gap-2">
            <Button type="button" size="sm" preset="outline" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={disabled || effortPending}
              onClick={submit}
            >
              {t('agents.apply')}
            </Button>
          </div>
        </div>
      </ContentDialog>
    </Dialog.Root>
  )
}
