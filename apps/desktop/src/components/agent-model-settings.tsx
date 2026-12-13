import { useI18n } from '@/i18n'
import { useCallback, useEffect, useRef, useState } from 'react'
import { List, RefreshCw } from 'lucide-react'
import { api, errorMessage } from '@/api'
import type { CliCapabilities, CliConfig, CliModelCatalog } from '@/bindings'
import { cliNames } from '@/lib/cli-labels'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/components/ui/button'
import { SettingRow } from '@/components/shared/setting-row'
import { Input } from '@/components/ui/input'
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select'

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

export function AgentModelSettings({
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
  const supported = capabilities
    ? capabilities.model_override || capabilities.reasoning_override
    : true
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
  const modelMissing =
    !!agent.model && !catalog?.models.some((model) => model.id === agent.model)
  const effortMissing =
    !!agent.reasoning_effort && !efforts.includes(agent.reasoning_effort)

  const selectModel = (model: string) => {
    const next = catalog?.models.find(
      (item) => item.id === (model || catalog.default_model),
    )
    const allowed = next?.reasoning_efforts ?? catalog?.reasoning_efforts
    onChange({
      model: model || null,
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
              variant="ghost"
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
            <div className="w-48 max-w-full sm:w-64">
              {catalog?.model_list_supported !== true || manualModel ? (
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
              ) : (
                <NativeSelect
                  id={`model-${agent.id}`}
                  disabled={disabled || !modelSupported}
                  value={agent.model ?? ''}
                  aria-describedby={descriptionId}
                  onChange={(event) => {
                    if (event.target.value === '__pivor_custom__') {
                      setManualModel(true)
                      window.requestAnimationFrame(() =>
                        document.getElementById(`model-${agent.id}`)?.focus(),
                      )
                    } else selectModel(event.target.value)
                  }}
                >
                  <NativeSelectOption value="">
                    {t('common.useCliDefault')}
                  </NativeSelectOption>
                  {modelMissing && (
                    <NativeSelectOption value={agent.model!}>
                      {agent.model} {t('models.unlisted')}
                    </NativeSelectOption>
                  )}
                  {catalog?.models.map((model) => (
                    <NativeSelectOption key={model.id} value={model.id}>
                      {model.name}
                    </NativeSelectOption>
                  ))}
                  {agent.id === 'claude' && (
                    <NativeSelectOption value="__pivor_custom__">
                      {t('models.custom')}
                    </NativeSelectOption>
                  )}
                </NativeSelect>
              )}
            </div>
            {manualModel && catalog?.model_list_supported && (
              <Button
                type="button"
                size="icon-sm"
                variant="ghost"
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
            <div className="w-48 max-w-full sm:w-64">
              <NativeSelect
                id={`effort-${agent.id}`}
                disabled={disabled || !reasoningSupported}
                value={agent.reasoning_effort ?? ''}
                aria-describedby={descriptionId}
                onChange={(event) =>
                  onChange({ reasoning_effort: event.target.value || null })
                }
              >
                <NativeSelectOption value="">
                  {t('common.useCliDefault')}
                </NativeSelectOption>
                {effortMissing && (
                  <NativeSelectOption value={agent.reasoning_effort!}>
                    {agent.reasoning_effort} {t('models.unlisted')}
                  </NativeSelectOption>
                )}
                {efforts.map((effort) => (
                  <NativeSelectOption key={effort} value={effort}>
                    {effort}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
            </div>
          )}
        </SettingRow>
      )}
    </>
  )
}
