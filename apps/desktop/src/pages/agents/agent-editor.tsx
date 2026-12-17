import { useI18n } from '@/i18n'
import { useState } from 'react'
import { Dialog } from 'radix-ui'
import type {
  AgentConfig,
  CliConfig,
  CliId,
  CliStatus,
  PermissionMode,
} from '@/bindings'
import { ContentDialog } from '@/components/shared/content-dialog'
import { CopyButton } from '@/components/shared/copy-button'
import { HelpTooltip } from '@/components/shared/help-tooltip'
import { SettingRow } from '@/components/shared/setting-row'
import { ModelSettings, ZcodeModelSettings } from '@/pages/cli/model-settings'
import { Button } from '@/ui/components/button'
import { Input } from '@/ui/components/input'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import { SurfaceCard } from '@/ui/components/surface-card'
import { Switch } from '@/ui/components/switch'
import { Textarea } from '@/ui/components/textarea'
import { cliIds, cliNames } from '@/lib/cli-labels'
import { modelCatalogKey } from '@/lib/model-selection'
import { taskPermission } from '@/lib/task-labels'

function createAgentId() {
  const raw =
    typeof crypto !== 'undefined' && 'randomUUID' in crypto
      ? crypto.randomUUID().replace(/-/g, '')
      : `${Date.now().toString(16)}${Math.random().toString(16).slice(2)}`
  return `agt_${raw.slice(0, 12)}`
}

export function createEmptyAgent(defaultCli: CliId): AgentConfig {
  return {
    id: createAgentId(),
    name: '',
    description: null,
    cli_id: defaultCli,
    enabled: true,
    model: null,
    reasoning_effort: null,
    permission: null,
    worktree: null,
    instructions: null,
  }
}

function utf8Bytes(value: string) {
  return new TextEncoder().encode(value).length
}

export function AgentEditor({
  open,
  mode,
  initial,
  existingAgents,
  clis,
  cliStatuses,
  defaultWorktree,
  disabled,
  onEnvironmentChanged,
  onClose,
  onSubmit,
}: {
  open: boolean
  mode: 'create' | 'edit'
  initial: AgentConfig
  existingAgents: AgentConfig[]
  clis: CliConfig[]
  cliStatuses: CliStatus[]
  defaultWorktree: boolean
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onClose: () => void
  onSubmit: (agent: AgentConfig) => string | undefined
}) {
  const { t } = useI18n()
  const [draft, setDraft] = useState<AgentConfig>(initial)
  const [error, setError] = useState('')
  const [effortPending, setEffortPending] = useState(false)

  const boundCli = clis.find((item) => item.id === draft.cli_id) ?? clis[0]
  const boundStatus = cliStatuses.find(
    (item) => item.config.id === draft.cli_id,
  )
  const resolvedPath =
    boundStatus?.config.executable === boundCli?.executable
      ? boundStatus.resolved_path
      : null
  const cliReadOnlyLimit = boundCli?.permission === 'read_only'
  const isHermes = draft.cli_id === 'hermes'
  const permissionValue = draft.permission ?? ''
  const worktreeValue =
    draft.worktree === null ? '' : draft.worktree ? 'true' : 'false'

  const handleCliChange = (nextCli: CliId) => {
    const nextConfig = clis.find((item) => item.id === nextCli)
    setError('')
    setDraft((current) => ({
      ...current,
      cli_id: nextCli,
      model: null,
      reasoning_effort: null,
      permission:
        current.permission === 'allow_edits' &&
        nextConfig?.permission === 'read_only'
          ? null
          : current.permission === 'read_only' && nextCli === 'hermes'
            ? null
            : current.permission,
    }))
  }

  const validateAndSubmit = () => {
    const name = draft.name.trim()
    if (!name) {
      setError(t('agents.errorNameRequired'))
      return
    }
    if (Array.from(name).length > 64) {
      setError(t('agents.errorNameTooLong'))
      return
    }
    if (
      existingAgents.some(
        (item) =>
          item.id !== draft.id &&
          item.name.trim().toLowerCase() === name.toLowerCase(),
      )
    ) {
      setError(t('agents.errorDuplicateName'))
      return
    }
    const description = draft.description?.trim() || null
    if (description && Array.from(description).length > 512) {
      setError(t('agents.errorDescriptionTooLong'))
      return
    }
    const instructions = draft.instructions?.trim() || null
    if (instructions && utf8Bytes(instructions) > 8192) {
      setError(t('agents.errorInstructionsTooLong'))
      return
    }
    if (draft.permission === 'allow_edits' && cliReadOnlyLimit) {
      setError(t('agents.errorPermissionExceedsCli'))
      return
    }
    if (draft.permission === 'read_only' && isHermes) {
      setError(t('agents.errorHermesReadOnly'))
      return
    }
    const submitError = onSubmit({
      ...draft,
      name,
      description,
      model: draft.model?.trim() || null,
      reasoning_effort: draft.reasoning_effort?.trim() || null,
      instructions,
    })
    if (submitError) setError(submitError)
  }

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose()
      }}
    >
      <ContentDialog
        title={
          mode === 'create' ? t('agents.createTitle') : t('agents.editTitle')
        }
        description={t('agents.editorDescription')}
        className="h-auto max-h-[88vh] max-w-2xl"
      >
        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain border-y border-border">
          <div className="space-y-4 p-5">
            <SurfaceCard padding="none">
              {mode === 'edit' && (
                <SettingRow title={t('agents.id')} responsive>
                  {() => (
                    <div className="flex items-center gap-1.5">
                      <code className="rounded bg-muted px-2 py-1 font-mono text-xs text-foreground select-text">
                        {draft.id}
                      </code>
                      <CopyButton text={draft.id} label={t('agents.id')} />
                    </div>
                  )}
                </SettingRow>
              )}
              <SettingRow
                title={t('agents.name')}
                htmlFor="agent-name"
                description={t('agents.nameHint')}
                responsive
              >
                {(descriptionId) => (
                  <div className="w-48 max-w-full sm:w-64">
                    <Input
                      id="agent-name"
                      disabled={disabled}
                      value={draft.name}
                      maxLength={64}
                      aria-describedby={descriptionId}
                      placeholder={t('agents.namePlaceholder')}
                      onChange={(event) => {
                        setError('')
                        setDraft((current) => ({
                          ...current,
                          name: event.target.value,
                        }))
                      }}
                    />
                  </div>
                )}
              </SettingRow>
              <div className="space-y-1.5 px-3.5 py-3">
                <label
                  htmlFor="agent-description"
                  className="block text-sm font-medium text-foreground"
                >
                  {t('agents.description')}
                </label>
                <p
                  id="agent-description-hint"
                  className="text-xs text-muted-foreground"
                >
                  {t('agents.descriptionHint')}
                </p>
                <Textarea
                  id="agent-description"
                  disabled={disabled}
                  rows={2}
                  value={draft.description ?? ''}
                  maxLength={512}
                  aria-describedby="agent-description-hint"
                  placeholder={t('agents.descriptionPlaceholder')}
                  onChange={(event) => {
                    setError('')
                    setDraft((current) => ({
                      ...current,
                      description: event.target.value || null,
                    }))
                  }}
                />
              </div>
              <SettingRow
                title={t('agents.boundCli')}
                htmlFor="agent-cli"
                description={
                  boundCli && !boundCli.enabled
                    ? t('agents.boundCliDisabledHint', {
                        cli: cliNames[draft.cli_id],
                      })
                    : t('agents.boundCliHint')
                }
                responsive
              >
                {(descriptionId) => (
                  <div className="w-48 max-w-full sm:w-64">
                    <NativeSelect
                      id="agent-cli"
                      disabled={disabled}
                      value={draft.cli_id}
                      aria-describedby={descriptionId}
                      onChange={(event) =>
                        handleCliChange(event.target.value as CliId)
                      }
                    >
                      {cliIds.map((id) => (
                        <NativeSelectOption key={id} value={id}>
                          {cliNames[id]}
                        </NativeSelectOption>
                      ))}
                    </NativeSelect>
                  </div>
                )}
              </SettingRow>
              <SettingRow
                title={t('agents.enabled')}
                htmlFor="agent-enabled"
                description={t('agents.enabledDescription')}
                hint={t('agents.enabledHint')}
              >
                {(descriptionId) => (
                  <Switch
                    id="agent-enabled"
                    checked={draft.enabled}
                    disabled={disabled}
                    aria-describedby={descriptionId}
                    onCheckedChange={(enabled) =>
                      setDraft((current) => ({ ...current, enabled }))
                    }
                  />
                )}
              </SettingRow>
            </SurfaceCard>

            <SurfaceCard padding="none">
              {boundCli &&
                (draft.cli_id === 'zcode' ? (
                  <ZcodeModelSettings
                    cli={{
                      ...boundCli,
                      model: draft.model,
                      reasoning_effort: draft.reasoning_effort,
                    }}
                    disabled={disabled}
                    defaultLabel={t('agents.followCli')}
                    idPrefix="agent-"
                    onChange={(patch) =>
                      setDraft((current) => ({
                        ...current,
                        ...(patch.model !== undefined
                          ? { model: patch.model }
                          : {}),
                        ...(patch.reasoning_effort !== undefined
                          ? { reasoning_effort: patch.reasoning_effort }
                          : {}),
                      }))
                    }
                  />
                ) : (
                  <ModelSettings
                    key={modelCatalogKey(
                      draft.cli_id,
                      boundCli.executable,
                      resolvedPath,
                    )}
                    cli={{
                      ...boundCli,
                      model: draft.model,
                      reasoning_effort: draft.reasoning_effort,
                    }}
                    capabilities={boundStatus?.capabilities}
                    resolvedPath={resolvedPath}
                    disabled={disabled}
                    defaultLabel={t('agents.followCli')}
                    idPrefix="agent-"
                    fallbackModel={boundCli.model}
                    fallbackReasoningEffort={boundCli.reasoning_effort}
                    onEnvironmentChanged={onEnvironmentChanged}
                    onPendingEffortChange={setEffortPending}
                    onChange={(patch) =>
                      setDraft((current) => ({
                        ...current,
                        ...(patch.model !== undefined
                          ? { model: patch.model }
                          : {}),
                        ...(patch.reasoning_effort !== undefined
                          ? { reasoning_effort: patch.reasoning_effort }
                          : {}),
                      }))
                    }
                  />
                ))}
              <SettingRow
                title={t('cli.permissions')}
                htmlFor="agent-permission"
                description={
                  cliReadOnlyLimit
                    ? t('agents.permissionLimitedByCli', {
                        cli: cliNames[draft.cli_id],
                      })
                    : t('cli.permissionHint')
                }
                hint={t('agents.permissionInherit', {
                  cli: cliNames[draft.cli_id],
                  permission: taskPermission(boundCli?.permission),
                })}
                responsive
              >
                {(descriptionId) => (
                  <div className="w-48 max-w-full sm:w-64">
                    <NativeSelect
                      id="agent-permission"
                      disabled={disabled}
                      value={permissionValue}
                      aria-describedby={descriptionId}
                      onChange={(event) => {
                        setError('')
                        const next = event.target.value as PermissionMode | ''
                        setDraft((current) => ({
                          ...current,
                          permission: next || null,
                        }))
                      }}
                    >
                      <NativeSelectOption value="">
                        {t('agents.followCli')}
                      </NativeSelectOption>
                      <NativeSelectOption value="read_only" disabled={isHermes}>
                        {t('cli.readOnly')}
                      </NativeSelectOption>
                      <NativeSelectOption
                        value="allow_edits"
                        disabled={cliReadOnlyLimit}
                      >
                        {t('cli.allowEdits')}
                      </NativeSelectOption>
                    </NativeSelect>
                  </div>
                )}
              </SettingRow>
              <SettingRow
                title={t('agents.worktree')}
                htmlFor="agent-worktree"
                description={t('agents.worktreeDescription')}
                hint={t(
                  defaultWorktree
                    ? 'agents.worktreeGlobalOn'
                    : 'agents.worktreeGlobalOff',
                )}
                responsive
              >
                {(descriptionId) => (
                  <div className="w-48 max-w-full sm:w-64">
                    <NativeSelect
                      id="agent-worktree"
                      disabled={disabled}
                      value={worktreeValue}
                      aria-describedby={descriptionId}
                      onChange={(event) => {
                        const value = event.target.value
                        setDraft((current) => ({
                          ...current,
                          worktree: value === '' ? null : value === 'true',
                        }))
                      }}
                    >
                      <NativeSelectOption value="">
                        {t('agents.followGlobal')}
                      </NativeSelectOption>
                      <NativeSelectOption value="true">
                        {t('agents.worktreeAlways')}
                      </NativeSelectOption>
                      <NativeSelectOption value="false">
                        {t('agents.worktreeNever')}
                      </NativeSelectOption>
                    </NativeSelect>
                  </div>
                )}
              </SettingRow>
            </SurfaceCard>

            <SurfaceCard padding="none">
              <div className="space-y-2 p-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="inline-flex items-center gap-1.5">
                    <label
                      htmlFor="agent-instructions"
                      className="text-sm font-medium text-foreground"
                    >
                      {t('agents.instructions')}
                    </label>
                    <HelpTooltip content={t('agents.instructionsHint')} />
                  </div>
                  <span className="text-xs text-muted-foreground tabular-nums">
                    {utf8Bytes(draft.instructions ?? '')} / 8192 B
                  </span>
                </div>
                <p
                  id="agent-instructions-description"
                  className="text-xs text-muted-foreground"
                >
                  {t('agents.instructionsDescription')}
                </p>
                <Textarea
                  id="agent-instructions"
                  disabled={disabled}
                  rows={5}
                  aria-describedby="agent-instructions-description"
                  value={draft.instructions ?? ''}
                  placeholder={t('agents.instructionsPlaceholder')}
                  onChange={(event) => {
                    setError('')
                    setDraft((current) => ({
                      ...current,
                      instructions: event.target.value || null,
                    }))
                  }}
                />
              </div>
            </SurfaceCard>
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
              onClick={validateAndSubmit}
            >
              {mode === 'create' ? t('agents.add') : t('agents.apply')}
            </Button>
          </div>
        </div>
      </ContentDialog>
    </Dialog.Root>
  )
}
