import { useI18n } from '@/i18n'
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { List, RefreshCw } from 'lucide-react'
import { api, errorMessage } from '@/api'
import type { CliCapabilities, CliConfig, CliId, CliModelCatalog } from '@/bindings'
import { cliNames } from '@/lib/cli-labels'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/ui/components/button'
import { SettingRow } from '@/components/shared/setting-row'
import { Input } from '@/ui/components/input'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import zcodePlanModels from '../../../../../crates/service/src/adapters/zcode/plan-models.json'

type Props = {
  cli: CliConfig
  capabilities?: CliCapabilities
  resolvedPath: string | null
  disabled: boolean
  defaultLabel?: string
  idPrefix?: string
  fallbackModel?: string | null
  fallbackReasoningEffort?: string | null
  onEnvironmentChanged?: () => Promise<void>
  onChange: (patch: Partial<CliConfig>) => void
}

type Query = {
  key: string
  catalog?: CliModelCatalog
  loading: boolean
  error?: string
}

const catalogCache = new Map<string, CliModelCatalog>()

function catalogCacheKey(
  cliId: CliId,
  executable: string,
  resolvedPath: string | null,
) {
  return JSON.stringify([cliId, executable, resolvedPath ?? ''])
}

const zcodeSelections = [
  {
    field: 'model',
    id: 'model-zcode',
    title: 'models.override',
    description: 'zcode.fixedModelHint',
    options: zcodePlanModels.models.map((id) => ({ id })),
  },
  {
    field: 'reasoning_effort',
    id: 'effort-zcode',
    title: 'models.effortOverride',
    description: 'zcode.fixedEffortHint',
    options: zcodePlanModels.reasoningLevels.map((id) => ({ id })),
  },
] as const

function ModelSelect({
  id,
  disabled,
  descriptionId,
  defaultLabel,
  value,
  options,
  onChange,
  children,
}: {
  id: string
  disabled: boolean
  descriptionId?: string
  defaultLabel?: string
  value?: string | null
  options: readonly { id: string; name?: string }[]
  onChange: (value: string | null) => void
  children?: ReactNode
}) {
  const { t } = useI18n()
  return (
    <div className="w-48 max-w-full sm:w-64">
      <NativeSelect
        id={id}
        disabled={disabled}
        value={value ?? ''}
        aria-describedby={descriptionId}
        onChange={(event) => onChange(event.target.value || null)}
      >
        <NativeSelectOption value="">
          {defaultLabel ?? t('common.useCliDefault')}
        </NativeSelectOption>
        {value && !options.some((option) => option.id === value) && (
          <NativeSelectOption value={value}>
            {value} {t('models.unlisted')}
          </NativeSelectOption>
        )}
        {options.map(({ id, name }) => (
          <NativeSelectOption key={id} value={id}>
            {name ?? id}
          </NativeSelectOption>
        ))}
        {children}
      </NativeSelect>
    </div>
  )
}

export function ZcodeModelSettings({
  cli,
  disabled,
  defaultLabel,
  idPrefix = '',
  onChange,
}: Pick<Props, 'cli' | 'disabled' | 'defaultLabel' | 'idPrefix' | 'onChange'>) {
  const { t } = useI18n()

  return zcodeSelections.map(({ field, id, title, description, options }) => (
    <SettingRow
      key={field}
      title={t(title)}
      htmlFor={`${idPrefix}${id}`}
      description={t(description)}
      responsive
    >
      {(descriptionId) => (
        <ModelSelect
          id={`${idPrefix}${id}`}
          disabled={disabled}
          descriptionId={descriptionId}
          defaultLabel={defaultLabel}
          value={cli[field]}
          options={options}
          onChange={(value) => onChange({ [field]: value })}
        />
      )}
    </SettingRow>
  ))
}

export function ModelSettings({
  cli,
  capabilities,
  resolvedPath,
  disabled,
  defaultLabel,
  idPrefix = '',
  fallbackModel,
  fallbackReasoningEffort,
  onEnvironmentChanged,
  onChange,
}: Props) {
  const { t } = useI18n()
  const executableFound = !!resolvedPath
  const key = catalogCacheKey(cli.id, cli.executable, resolvedPath)
  const [query, setQuery] = useState<Query | null>(() => {
    const cached = catalogCache.get(key)
    return cached ? { key, catalog: cached, loading: false } : null
  })
  const [manualModel, setManualModel] = useState(false)
  const generation = useRef(0)
  const notify = useToast()
  const supported =
    !capabilities ||
    capabilities.model_override ||
    capabilities.reasoning_override
  const load = useCallback(
    async (refresh: boolean) => {
      const current = ++generation.current
      const executable = cli.executable
      setQuery((previous) => ({
        key,
        catalog:
          previous?.key === key ? previous.catalog : catalogCache.get(key),
        loading: true,
      }))
      try {
        const catalog = await api.cliModels({
          cli_id: cli.id,
          executable,
          refresh,
        })
        catalogCache.set(key, catalog)
        if (current === generation.current) {
          setQuery({ key, catalog, loading: false })
          if (refresh)
            notify({ tone: 'success', message: () => t('models.refreshed') })
        }
      } catch (error) {
        if (current !== generation.current) return
        const message = errorMessage(error)
        if (refresh)
          notify({
            tone: 'error',
            message: () => t('models.refreshFailed', { message }),
          })
        setQuery((previous) => ({
          key,
          catalog:
            previous?.key === key ? previous.catalog : catalogCache.get(key),
          loading: false,
          error: message,
        }))
      } finally {
        if (refresh && current === generation.current)
          await onEnvironmentChanged?.()
      }
    },
    [cli.id, cli.executable, key, notify, t, onEnvironmentChanged],
  )

  useEffect(() => {
    if (disabled || !supported || !executableFound || catalogCache.has(key))
      return
    const request = generation.current
    const timer = window.setTimeout(() => {
      if (generation.current === request) void load(false)
    }, 400)
    return () => {
      window.clearTimeout(timer)
      generation.current += 1
    }
  }, [load, disabled, supported, executableFound, key])

  const current = query?.key === key ? query : null
  const catalog = current?.catalog
  const modelSupported =
    catalog?.model_override ?? capabilities?.model_override ?? false
  const reasoningSupported =
    catalog?.reasoning_override ?? capabilities?.reasoning_override ?? false
  const modelOverride = cli.model?.trim() || null
  const selected = catalog?.models.find(
    (model) =>
      model.id === (modelOverride ?? fallbackModel ?? catalog.default_model),
  )
  const efforts =
    selected?.reasoning_efforts ??
    catalog?.reasoning_efforts ??
    capabilities?.reasoning_efforts ??
    []
  const effortMissing =
    !!cli.reasoning_effort && !efforts.includes(cli.reasoning_effort)
  const inheritedEffortConflict =
    catalog &&
    modelOverride &&
    !cli.reasoning_effort &&
    fallbackReasoningEffort &&
    !efforts.includes(fallbackReasoningEffort)

  const selectModel = (model: string | null) => {
    const next = catalog?.models.find(
      (item) => item.id === (model ?? fallbackModel ?? catalog.default_model),
    )
    const allowed = next?.reasoning_efforts ?? catalog?.reasoning_efforts
    onChange({
      model,
      ...(cli.reasoning_effort &&
      allowed &&
      !allowed.includes(cli.reasoning_effort)
        ? { reasoning_effort: null }
        : {}),
    })
  }

  if (!supported)
    return (
      <SettingRow title={t('models.usesCli')} responsive>
        {null}
      </SettingRow>
    )

  return (
    <>
      <SettingRow
        title={t('models.override')}
        htmlFor={`${idPrefix}model-${cli.id}`}
        responsive
        description={
          <div className="space-y-1">
            <p>
              {t(
                !modelSupported
                  ? 'models.usesCli'
                  : catalog?.model_list_supported
                    ? 'models.catalogHint'
                    : cli.id === 'claude'
                      ? 'models.claudeHint'
                      : 'models.manualHint',
              )}
            </p>
            {catalog?.model_list_supported &&
              !catalog.models.length &&
              !current?.loading && (
                <p role="status">{t('models.noneListed')}</p>
              )}
            {current?.error && (
              <details className="group text-warning">
                <summary className="cursor-pointer">
                  {t('models.unavailable')}
                </summary>
                <p className="mt-1 text-muted-foreground select-text">
                  {t('models.loadFailed', { error: current.error })}
                </p>
              </details>
            )}
          </div>
        }
      >
        {(descriptionId) => (
          <>
            <Button
              type="button"
              size="icon-sm"
              preset="ghost"
              disabled={disabled || current?.loading || !executableFound}
              aria-label={t(
                cli.id === 'claude' && !catalog?.model_list_supported
                  ? 'models.refreshCapabilities'
                  : 'models.refreshForCli',
                { cli: cliNames[cli.id] },
              )}
              title={t(
                cli.id === 'claude' && !catalog?.model_list_supported
                  ? 'models.refreshCapabilities'
                  : 'models.refresh',
              )}
              onClick={() => void load(true)}
            >
              <RefreshCw
                aria-hidden="true"
                className={current?.loading ? 'size-3.5 spin' : 'size-3.5'}
              />
            </Button>
            {catalog?.model_list_supported !== true || manualModel ? (
              <div className="w-48 max-w-full sm:w-64">
                <Input
                  id={`${idPrefix}model-${cli.id}`}
                  disabled={disabled || !modelSupported}
                  value={cli.model ?? ''}
                  spellCheck={false}
                  autoComplete="off"
                  aria-describedby={descriptionId}
                  placeholder={t(
                    cli.id === 'claude'
                      ? 'models.claudePlaceholder'
                      : 'models.modelPlaceholder',
                  )}
                  onChange={(event) => {
                    setManualModel(true)
                    onChange({ model: event.target.value || null })
                  }}
                />
              </div>
            ) : (
              <ModelSelect
                id={`${idPrefix}model-${cli.id}`}
                disabled={disabled || !modelSupported}
                descriptionId={descriptionId}
                defaultLabel={defaultLabel}
                value={cli.model}
                options={catalog.models}
                onChange={(model) => {
                  if (model === '__pivor_custom__') {
                    setManualModel(true)
                    window.requestAnimationFrame(() =>
                      document
                        .getElementById(`${idPrefix}model-${cli.id}`)
                        ?.focus(),
                    )
                  } else selectModel(model)
                }}
              >
                {cli.id === 'claude' && (
                  <NativeSelectOption value="__pivor_custom__">
                    {t('models.custom')}
                  </NativeSelectOption>
                )}
              </ModelSelect>
            )}
            {manualModel && catalog?.model_list_supported && (
              <Button
                type="button"
                size="icon-sm"
                preset="ghost"
                disabled={disabled}
                title={t('models.chooseFromCatalog')}
                aria-label={t('models.chooseFromCatalog')}
                onClick={() => {
                  setManualModel(false)
                  window.requestAnimationFrame(() =>
                    document
                      .getElementById(`${idPrefix}model-${cli.id}`)
                      ?.focus(),
                  )
                }}
              >
                <List aria-hidden="true" />
              </Button>
            )}
          </>
        )}
      </SettingRow>
      {(reasoningSupported ||
        cli.reasoning_effort ||
        inheritedEffortConflict ||
        (!capabilities && !catalog)) && (
        <SettingRow
          title={t('models.effortOverride')}
          htmlFor={`${idPrefix}effort-${cli.id}`}
          description={
            <div className="space-y-1">
              <p>
                {t(reasoningSupported ? 'models.effortHint' : 'models.usesCli')}
              </p>
              {catalog && !current?.loading && effortMissing && (
                <p className="text-warning">{t('models.effortNotListed')}</p>
              )}
              {inheritedEffortConflict && (
                <p className="text-warning">
                  {t('models.inheritedEffortConflict', {
                    effort: fallbackReasoningEffort,
                  })}
                </p>
              )}
            </div>
          }
          responsive
        >
          {(descriptionId) => (
            <ModelSelect
              id={`${idPrefix}effort-${cli.id}`}
              disabled={disabled || !reasoningSupported}
              descriptionId={descriptionId}
              defaultLabel={defaultLabel}
              value={cli.reasoning_effort}
              options={efforts.map((id) => ({ id }))}
              onChange={(value) => onChange({ reasoning_effort: value })}
            />
          )}
        </SettingRow>
      )}
    </>
  )
}
