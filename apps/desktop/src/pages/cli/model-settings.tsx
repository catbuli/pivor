import { useI18n } from '@/i18n'
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import { List, RefreshCw } from 'lucide-react'
import { errorMessage } from '@/api'
import type { CliCapabilities, CliConfig, CliModelCatalog } from '@/bindings'
import { cliNames } from '@/lib/cli-labels'
import {
  catalogOnlyModels,
  fetchModelCatalog,
  fetchModelEfforts,
  isLegacyBareModel,
  modelCatalogCache,
  modelCatalogKey,
  modelChangeEffort,
  modelQueryDelayMs,
  reasoningEffortOptions,
  routedModelLabel,
  selectCatalogModel,
  settlePendingEffort,
  type PendingEffort,
} from '@/lib/model-selection'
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
  onPendingEffortChange?: (pending: boolean) => void
  onChange: (patch: Partial<CliConfig>) => void
}

type Query = {
  key: string
  catalog?: CliModelCatalog
  loading: boolean
  error?: string
}

type EffortQuery = {
  model: string
  error?: string
}

type AttemptedEfforts = {
  key: string
  models: Set<string>
}

const zcodeSelections = [
  {
    field: 'model',
    id: 'model-zcode',
    title: 'models.override',
    description: 'zcode.fixedModelDescription',
    hint: 'zcode.fixedModelHint',
    options: zcodePlanModels.models.map((id) => ({ id })),
  },
  {
    field: 'reasoning_effort',
    id: 'effort-zcode',
    title: 'models.effortOverride',
    description: 'models.effortDescription',
    hint: 'zcode.fixedEffortHint',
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
  interactiveApproval = cli.interactive_approval,
  onChange,
}: Pick<Props, 'cli' | 'disabled' | 'defaultLabel' | 'idPrefix' | 'onChange'> & {
  interactiveApproval?: boolean
}) {
  const { t } = useI18n()

  return zcodeSelections.map(
    ({ field, id, title, description, hint, options }) => (
      <SettingRow
        key={field}
        title={t(title)}
        htmlFor={`${idPrefix}${id}`}
        description={t(
          field === 'model' && interactiveApproval
            ? 'zcode.approvalModelDescription'
            : description,
        )}
        hint={t(hint)}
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
    ),
  )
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
  onPendingEffortChange,
  onChange,
}: Props) {
  const { t } = useI18n()
  const executableFound = !!resolvedPath
  const catalogOnly = catalogOnlyModels(cli.id)
  const key = modelCatalogKey(cli.id, cli.executable, resolvedPath)
  const [query, setQuery] = useState<Query | null>(() => {
    const cached = modelCatalogCache.get(key)
    return cached ? { key, catalog: cached, loading: false } : null
  })
  const [manualModel, setManualModel] = useState(false)
  const [effortQuery, setEffortQuery] = useState<EffortQuery | null>(null)
  const [pendingEffort, setPendingEffort] = useState<PendingEffort | null>(null)
  const generation = useRef(0)
  const effortGeneration = useRef(0)
  const attempted = useRef<AttemptedEfforts>({ key, models: new Set() })
  useEffect(
    () => () => {
      generation.current += 1
      effortGeneration.current += 1
    },
    [],
  )
  const notify = useToast()
  const supported =
    !capabilities ||
    capabilities.model_override ||
    capabilities.reasoning_override
  const load = useCallback(
    async (refresh: boolean) => {
      const current = ++generation.current
      effortGeneration.current += 1
      const executable = cli.executable
      const catalogFor = (previous: Query | null) =>
        previous?.key === key ? previous.catalog : modelCatalogCache.get(key)
      setQuery((previous) => ({
        key,
        catalog: catalogFor(previous),
        loading: true,
      }))
      setEffortQuery((previous) => (previous?.error ? previous : null))
      try {
        const catalog = await fetchModelCatalog({
          key,
          request: { cli_id: cli.id, executable, refresh },
          current: () => current === generation.current,
        })
        if (!catalog) {
          if (current === generation.current)
            setQuery((previous) => ({
              key,
              catalog: modelCatalogCache.get(key) ?? previous?.catalog,
              loading: false,
            }))
          return
        }
        attempted.current = { key, models: new Set() }
        setEffortQuery(null)
        setQuery({ key, catalog, loading: false })
        if (refresh)
          notify({ tone: 'success', message: () => t('models.refreshed') })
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
          catalog: catalogFor(previous),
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
  const loadEfforts = useCallback(
    async (model: string) => {
      const current = ++effortGeneration.current
      if (attempted.current.key !== key)
        attempted.current = { key, models: new Set() }
      setEffortQuery({ model })
      try {
        const catalog = await fetchModelEfforts({
          key,
          request: {
            cli_id: cli.id,
            executable: cli.executable,
            refresh: false,
            model,
          },
          current: () => current === effortGeneration.current,
        })
        if (current !== effortGeneration.current) return
        attempted.current.models.add(model)
        setEffortQuery(null)
        if (catalog) setQuery({ key, catalog, loading: false })
      } catch (error) {
        if (current !== effortGeneration.current) return
        setEffortQuery({ model, error: errorMessage(error) })
      }
    },
    [cli.id, cli.executable, key],
  )

  useEffect(() => {
    if (
      disabled ||
      !supported ||
      !executableFound ||
      modelCatalogCache.has(key)
    )
      return
    const request = generation.current
    const timer = window.setTimeout(() => {
      if (generation.current === request) void load(false)
    }, modelQueryDelayMs)
    return () => {
      window.clearTimeout(timer)
      generation.current += 1
    }
  }, [load, disabled, supported, executableFound, key])

  const current = query?.key === key ? query : null
  const catalog = current?.catalog
  const catalogLoading = current?.loading ?? false
  const modelSupported =
    catalog?.model_override ?? capabilities?.model_override ?? false
  const reasoningSupported =
    catalog?.reasoning_override ?? capabilities?.reasoning_override ?? false
  const modelOverride = cli.model?.trim() || null
  const effectiveModel =
    modelOverride ?? fallbackModel ?? catalog?.default_model ?? null
  const selected = selectCatalogModel(catalog, modelOverride, fallbackModel)
  const effortLookup =
    catalogOnly &&
    reasoningSupported &&
    selected?.reasoning_efforts_known === false
      ? selected.id
      : null

  const activeEffortQuery =
    effortQuery?.model === effortLookup ? effortQuery : null
  const effortLoading = activeEffortQuery !== null && !activeEffortQuery.error
  const effortError = activeEffortQuery?.error
  const effortLookupPending =
    !!effortLookup &&
    !effortError &&
    !(
      attempted.current.key === key &&
      attempted.current.models.has(effortLookup)
    )

  useEffect(() => {
    setEffortQuery((previous) =>
      previous?.model === effortLookup ? previous : null,
    )
    if (!effortLookup || !effortLookupPending || disabled || catalogLoading)
      return
    const request = effortGeneration.current
    const timer = window.setTimeout(() => {
      if (effortGeneration.current === request) void loadEfforts(effortLookup)
    }, modelQueryDelayMs)
    return () => {
      window.clearTimeout(timer)
      effortGeneration.current += 1
      setEffortQuery((previous) => (previous?.error ? previous : null))
    }
  }, [
    effortLookup,
    effortLookupPending,
    catalogLoading,
    disabled,
    key,
    loadEfforts,
  ])

  const pendingOutcome = settlePendingEffort(
    pendingEffort,
    selected,
    cli.reasoning_effort,
    effortLookupPending,
  )
  const effortPending = pendingOutcome === 'pending'
  const pendingEffortConfirmed =
    selected?.reasoning_efforts_known === true &&
    pendingEffort?.model === selected.id

  useLayoutEffect(() => {
    if (!pendingEffortConfirmed) return
    setPendingEffort(null)
    if (pendingOutcome === 'clear') onChange({ reasoning_effort: null })
  }, [onChange, pendingEffortConfirmed, pendingOutcome])

  useLayoutEffect(() => {
    onPendingEffortChange?.(effortPending)
    if (effortPending && onPendingEffortChange)
      return () => onPendingEffortChange(false)
  }, [effortPending, onPendingEffortChange])

  const { state: effortState, efforts } = reasoningEffortOptions({
    cliId: cli.id,
    model: selected,
    catalog,
    capabilities,
    loading: effortLoading || catalogLoading,
  })
  const effortSelectable = effortState === 'known' || effortState === 'legacy'
  const legacyBare = isLegacyBareModel(cli.id, effectiveModel)
  const effortMissing =
    !!cli.reasoning_effort &&
    effortSelectable &&
    !efforts.includes(cli.reasoning_effort)
  const inheritedEffortConflict =
    !!catalog &&
    !!modelOverride &&
    !cli.reasoning_effort &&
    !!fallbackReasoningEffort &&
    effortSelectable &&
    !efforts.includes(fallbackReasoningEffort)
  const modelDisabled =
    disabled || !modelSupported || (catalogOnly && catalogLoading)
  const manualEntry =
    !catalogOnly && (catalog?.model_list_supported !== true || manualModel)
  const modelOptions = catalogOnly
    ? (catalog?.models ?? []).map((model) => ({
        id: model.id,
        name: routedModelLabel(model.id, model.name),
      }))
    : (catalog?.models ?? [])
  const canClearSavedEffort =
    !!cli.reasoning_effort &&
    (reasoningSupported || (catalogOnly && !effortSelectable))
  const effortDisabled =
    disabled ||
    (!(reasoningSupported && effortSelectable) && !canClearSavedEffort)

  const selectModel = (model: string | null) => {
    const next = selectCatalogModel(catalog, model, fallbackModel)
    const effort = cli.reasoning_effort
    const outcome = modelChangeEffort(cli.id, next, effort, catalog)
    setPendingEffort(
      outcome === 'pending' && next && effort
        ? { model: next.id, effort }
        : null,
    )
    onChange({
      model,
      ...(outcome === 'clear' ? { reasoning_effort: null } : {}),
    })
  }

  if (!supported && !(catalogOnly && canClearSavedEffort))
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
        hint={
          modelSupported &&
          (catalogOnly
            ? t('models.deepseekHint')
            : cli.id === 'claude' &&
              !catalog?.model_list_supported &&
              t('models.claudeHint'))
        }
        description={
          <div className="space-y-1">
            <p>
              {t(
                !modelSupported
                  ? 'models.usesCli'
                  : catalogOnly || catalog?.model_list_supported
                    ? 'models.catalogDescription'
                    : cli.id === 'claude'
                      ? 'models.claudeDescription'
                      : 'models.manualDescription',
              )}
            </p>
            {catalog &&
              !catalog.models.length &&
              !catalogLoading &&
              (catalog.model_list_supported || catalogOnly) && (
                <p role="status">{t('models.noneListed')}</p>
              )}
            {legacyBare && effectiveModel && (
              <p className="text-warning">
                {t('models.legacyBareModel', { model: effectiveModel })}
              </p>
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
              disabled={disabled || catalogLoading || !executableFound}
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
                className={catalogLoading ? 'size-3.5 spin' : 'size-3.5'}
              />
            </Button>
            {manualEntry ? (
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
                disabled={modelDisabled}
                descriptionId={descriptionId}
                defaultLabel={defaultLabel}
                value={cli.model}
                options={modelOptions}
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
          hint={
            reasoningSupported && catalogOnly && t('models.deepseekEffortHint')
          }
          description={
            <div className="space-y-1">
              <p>
                {t(
                  !reasoningSupported
                    ? 'models.usesCli'
                    : effortState === 'unsupported'
                      ? 'models.effortUnsupported'
                      : 'models.effortDescription',
                )}
              </p>
              {effortState === 'loading' && (
                <p role="status">{t('models.effortLoading')}</p>
              )}
              {effortError && (
                <p className="text-warning">
                  {t('models.effortLoadFailed', { error: effortError })}
                </p>
              )}
              {catalog && !catalogLoading && effortMissing && (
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
              disabled={effortDisabled}
              descriptionId={descriptionId}
              defaultLabel={defaultLabel}
              value={cli.reasoning_effort}
              options={efforts.map((id) => ({ id }))}
              onChange={(value) => {
                setPendingEffort(null)
                onChange({ reasoning_effort: value })
              }}
            />
          )}
        </SettingRow>
      )}
    </>
  )
}
