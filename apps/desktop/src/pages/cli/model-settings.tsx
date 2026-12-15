import { useI18n } from '@/i18n'
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { List, RefreshCw } from 'lucide-react'
import { api, errorMessage } from '@/api'
import type { CliCapabilities, CliConfig, CliModelCatalog } from '@/bindings'
import { cliNames } from '@/lib/cli-labels'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/ui/components/button'
import { SettingRow } from '@/components/shared/setting-row'
import { Input } from '@/ui/components/input'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import zcodePlanModels from '../../../../../crates/service/src/adapters/zcode/plan-models.json'

type Props = {
  agent: CliConfig
  capabilities?: CliCapabilities
  executableFound: boolean
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onChange: (patch: Partial<CliConfig>) => void
}

type Query = {
  executable: string
  catalog?: CliModelCatalog
  loading: boolean
  error?: string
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
  value,
  options,
  onChange,
  children,
}: {
  id: string
  disabled: boolean
  descriptionId?: string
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
          {t('common.useCliDefault')}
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
  agent,
  disabled,
  onChange,
}: Pick<Props, 'agent' | 'disabled' | 'onChange'>) {
  const { t } = useI18n()

  return zcodeSelections.map(({ field, id, title, description, options }) => (
    <SettingRow
      key={field}
      title={t(title)}
      htmlFor={id}
      description={t(description)}
      responsive
    >
      {(descriptionId) => (
        <ModelSelect
          id={id}
          disabled={disabled}
          descriptionId={descriptionId}
          value={agent[field]}
          options={options}
          onChange={(value) => onChange({ [field]: value })}
        />
      )}
    </SettingRow>
  ))
}

export function ModelSettings({
  agent,
  capabilities,
  executableFound,
  disabled,
  onEnvironmentChanged,
  onChange,
}: Props) {
  const { t } = useI18n()
  const [query, setQuery] = useState<Query | null>(null)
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
      const executable = agent.executable
      setQuery((previous) => ({
        executable,
        catalog:
          !refresh && previous?.executable === executable
            ? previous.catalog
            : undefined,
        loading: true,
      }))
      try {
        const catalog = await api.agentModels({
          cli_id: agent.id,
          executable,
          refresh,
        })
        if (current === generation.current) {
          if (!refresh) setQuery({ executable, catalog, loading: false })
          else notify({ tone: 'success', message: () => t('models.refreshed') })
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
          executable,
          catalog:
            previous?.executable === executable ? previous.catalog : undefined,
          loading: false,
          error: message,
        }))
      } finally {
        if (refresh && current === generation.current)
          await onEnvironmentChanged()
      }
    },
    [agent.id, agent.executable, notify, t, onEnvironmentChanged],
  )

  useEffect(() => {
    if (disabled || !supported || !executableFound) return
    const request = generation.current
    const timer = window.setTimeout(() => {
      if (generation.current === request) void load(false)
    }, 400)
    return () => {
      window.clearTimeout(timer)
      generation.current += 1
    }
  }, [load, disabled, supported, executableFound])

  const current = query?.executable === agent.executable ? query : null
  const catalog = current?.catalog
  const modelSupported =
    catalog?.model_override ?? capabilities?.model_override ?? false
  const reasoningSupported =
    catalog?.reasoning_override ?? capabilities?.reasoning_override ?? false
  const selected = catalog?.models.find(
    (model) => model.id === (agent.model ?? catalog.default_model),
  )
  const efforts =
    selected?.reasoning_efforts ??
    catalog?.reasoning_efforts ??
    capabilities?.reasoning_efforts ??
    []
  const effortMissing =
    !!agent.reasoning_effort && !efforts.includes(agent.reasoning_effort)

  const selectModel = (model: string | null) => {
    const next = catalog?.models.find(
      (item) => item.id === (model ?? catalog.default_model),
    )
    const allowed = next?.reasoning_efforts ?? catalog?.reasoning_efforts
    onChange({
      model,
      ...(agent.reasoning_effort &&
      allowed &&
      !allowed.includes(agent.reasoning_effort)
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
        htmlFor={`model-${agent.id}`}
        responsive
        description={
          <div className="space-y-1">
            <p>
              {t(
                !modelSupported
                  ? 'models.usesCli'
                  : catalog?.model_list_supported
                    ? 'models.catalogHint'
                    : agent.id === 'claude'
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
                agent.id === 'claude' && !catalog?.model_list_supported
                  ? 'models.refreshCapabilities'
                  : 'models.refreshForAgent',
                { agent: cliNames[agent.id] },
              )}
              title={t(
                agent.id === 'claude' && !catalog?.model_list_supported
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
                  id={`model-${agent.id}`}
                  disabled={disabled || !modelSupported}
                  value={agent.model ?? ''}
                  spellCheck={false}
                  autoComplete="off"
                  aria-describedby={descriptionId}
                  placeholder={t(
                    agent.id === 'claude'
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
                id={`model-${agent.id}`}
                disabled={disabled || !modelSupported}
                descriptionId={descriptionId}
                value={agent.model}
                options={catalog.models}
                onChange={(model) => {
                  if (model === '__pivor_custom__') {
                    setManualModel(true)
                    window.requestAnimationFrame(() =>
                      document.getElementById(`model-${agent.id}`)?.focus(),
                    )
                  } else selectModel(model)
                }}
              >
                {agent.id === 'claude' && (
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
                    document.getElementById(`model-${agent.id}`)?.focus(),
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
        agent.reasoning_effort ||
        (!capabilities && !catalog)) && (
        <SettingRow
          title={t('models.effortOverride')}
          htmlFor={`effort-${agent.id}`}
          description={
            <div className="space-y-1">
              <p>
                {t(reasoningSupported ? 'models.effortHint' : 'models.usesCli')}
              </p>
              {catalog && !current?.loading && effortMissing && (
                <p className="text-warning">{t('models.effortNotListed')}</p>
              )}
            </div>
          }
          responsive
        >
          {(descriptionId) => (
            <ModelSelect
              id={`effort-${agent.id}`}
              disabled={disabled || !reasoningSupported}
              descriptionId={descriptionId}
              value={agent.reasoning_effort}
              options={efforts.map((id) => ({ id }))}
              onChange={(value) => onChange({ reasoning_effort: value })}
            />
          )}
        </SettingRow>
      )}
    </>
  )
}
