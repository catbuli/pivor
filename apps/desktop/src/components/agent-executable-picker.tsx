import { useI18n } from '@/i18n'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import {
  Check,
  ChevronRight,
  LoaderCircle,
  RefreshCw,
  Settings2,
} from 'lucide-react'
import { Collapsible, Dialog, RadioGroup } from 'radix-ui'
import { api, errorMessage } from '@/api'
import type { CliId, ExecutableCandidates } from '@/bindings'
import {
  cliDefaultExecutables,
  cliNames,
  executableOrigin,
} from '@/lib/cli-labels'
import { cn } from '@/lib/utils'
import { ContentDialog } from '@/components/shared/content-dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { SettingRow } from '@/components/shared/setting-row'

type AgentExecutablePickerProps = {
  cliId: CliId
  executable: string
  resolvedPath?: string | null
  issue?: ReactNode
  disabled: boolean
  onSelect: (path: string, resolvedPath: string) => void
}

type ScanState = {
  loading: boolean
  result?: ExecutableCandidates
  error?: string
}

const optionClassName =
  'flex w-full cursor-pointer items-center gap-3 rounded-lg border border-border bg-surface px-3.5 py-2.5 text-left transition-interactive outline-none hover:bg-accent/60 focus-visible:ring-3 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50 data-[state=checked]:border-brand data-[state=checked]:bg-selected/60 data-[state=checked]:hover:bg-selected/60'

function SelectionIndicator() {
  return (
    <RadioGroup.Indicator className="flex size-5 shrink-0 items-center justify-center rounded-full bg-selected text-brand">
      <Check aria-hidden="true" className="size-3.5" />
    </RadioGroup.Indicator>
  )
}

export function AgentExecutablePicker({
  cliId,
  executable,
  resolvedPath,
  issue,
  disabled,
  onSelect,
}: AgentExecutablePickerProps) {
  const { t } = useI18n()
  const defaultExecutable = cliDefaultExecutables[cliId]
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState(executable)
  const [customPath, setCustomPath] = useState('')
  const [customMode, setCustomMode] = useState(false)
  const [unavailableOpen, setUnavailableOpen] = useState(false)
  const [scan, setScan] = useState<ScanState>({ loading: false })
  const [validating, setValidating] = useState(false)
  const [validationError, setValidationError] = useState<string>()
  const generation = useRef(0)
  const options = useRef<HTMLDivElement>(null)
  const customInputId = `custom-path-${cliId}`
  const available =
    scan.result?.candidates.filter((candidate) => candidate.startup_verified) ??
    []
  const unavailable =
    scan.result?.candidates.filter(
      (candidate) => !candidate.startup_verified,
    ) ?? []
  const customSelected =
    customMode ||
    (draft !== defaultExecutable &&
      !available.some((candidate) => candidate.path === draft))
  const selectedValue = customSelected ? 'custom' : draft
  const nextValue = customSelected ? customPath.trim() : draft
  const automaticPath = scan.result
    ? scan.result.resolved_path
    : executable === defaultExecutable
      ? resolvedPath
      : null
  const automaticCandidate = scan.result?.candidates.find(
    (candidate) => candidate.path === automaticPath,
  )
  const automaticUnavailable =
    !!scan.result && !automaticCandidate?.startup_verified
  const automaticError =
    !customSelected && draft === defaultExecutable ? validationError : null

  useEffect(
    () => () => {
      generation.current += 1
    },
    [],
  )

  const discover = async () => {
    const current = ++generation.current
    setScan((previous) => ({ ...previous, loading: true, error: undefined }))
    setValidationError(undefined)
    try {
      const [automatic, configured] = await Promise.all([
        api.discoverExecutables({
          cli_id: cliId,
          executable: defaultExecutable,
        }),
        executable !== defaultExecutable
          ? api.discoverExecutables({ cli_id: cliId, executable })
          : undefined,
      ])
      if (current !== generation.current) return
      const candidates = new Map(
        [...(configured?.candidates ?? []), ...automatic.candidates].map(
          (candidate) => [candidate.path, candidate],
        ),
      )
      setScan({
        loading: false,
        result: {
          resolved_path: automatic.resolved_path,
          candidates: [...candidates.values()],
          truncated: automatic.truncated || !!configured?.truncated,
        },
      })
    } catch (error) {
      if (current === generation.current)
        setScan((previous) => ({
          ...previous,
          loading: false,
          error: errorMessage(error),
        }))
    }
  }

  const changeOpen = (next: boolean) => {
    setOpen(next)
    setValidating(false)
    setValidationError(undefined)
    if (next) {
      setDraft(executable)
      setCustomPath(executable === defaultExecutable ? '' : executable)
      setCustomMode(false)
      setUnavailableOpen(false)
      setScan({ loading: false })
      void discover()
    } else {
      generation.current += 1
    }
  }

  const confirm = async () => {
    if (disabled || scan.loading || validating || !nextValue) return
    const candidate = customSelected
      ? undefined
      : draft === defaultExecutable
        ? automaticCandidate
        : available.find((item) => item.path === draft)
    if (candidate?.startup_verified) {
      onSelect(nextValue, candidate.path)
      changeOpen(false)
      return
    }
    const current = ++generation.current
    setValidating(true)
    setValidationError(undefined)
    try {
      const result = await api.discoverExecutables({
        cli_id: cliId,
        executable: nextValue,
      })
      if (current !== generation.current) return
      const resolved = result.candidates.find(
        (item) => item.path === result.resolved_path,
      )
      if (!result.resolved_path || !resolved) {
        setValidationError(t('executables.notFound'))
        return
      }
      if (!resolved.startup_verified) {
        setValidationError(
          t('executables.validationFailed', {
            error: resolved.detail.trim() || t('executables.startupFailed'),
          }),
        )
        return
      }
      onSelect(nextValue, result.resolved_path)
      changeOpen(false)
    } catch (error) {
      if (current === generation.current)
        setValidationError(
          t('executables.validationFailed', { error: errorMessage(error) }),
        )
    } finally {
      if (current === generation.current) setValidating(false)
    }
  }

  return (
    <Dialog.Root open={open} onOpenChange={changeOpen}>
      <SettingRow
        title={t('agent.path')}
        description={
          <div className="space-y-1">
            <p className="flex flex-wrap items-baseline gap-x-2 select-text">
              <span>
                {t(
                  executable === defaultExecutable
                    ? 'executables.autoDetect'
                    : 'executables.customPath',
                )}
              </span>
              <code className="min-w-0">{resolvedPath || executable}</code>
            </p>
            {issue}
          </div>
        }
      >
        <Dialog.Trigger asChild>
          <Button type="button" variant="outline" size="sm" disabled={disabled}>
            <Settings2 />
            {t('executables.change')}
          </Button>
        </Dialog.Trigger>
      </SettingRow>
      <ContentDialog
        title={t('executables.title', { agent: cliNames[cliId] })}
        aria-busy={validating}
        actions={
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            disabled={disabled || scan.loading || validating}
            aria-label={t('executables.rescan')}
            title={t('executables.rescan')}
            onClick={() => void discover()}
          >
            <RefreshCw
              aria-hidden="true"
              className={cn(scan.loading && 'spin')}
            />
          </Button>
        }
        onOpenAutoFocus={(event) => {
          const selected = options.current?.querySelector<HTMLButtonElement>(
            '[role="radio"][data-state="checked"]:enabled',
          )
          if (selected) {
            event.preventDefault()
            selected.focus()
          }
        }}
      >
        <div className="min-h-0 space-y-3 overflow-y-auto border-t border-border p-5">
          <p role="status" className="sr-only">
            {scan.loading ? t('executables.scanning') : ''}
          </p>
          {scan.error && (
            <p
              role="alert"
              className="wrap-anywhere text-xs text-danger select-text"
            >
              {t('executables.scanFailed', { error: scan.error })}
            </p>
          )}
          <RadioGroup.Root
            ref={options}
            value={selectedValue}
            disabled={disabled || validating}
            aria-label={t('executables.title', { agent: cliNames[cliId] })}
            aria-busy={scan.loading || validating}
            className="space-y-2"
            onValueChange={(value) => {
              setValidationError(undefined)
              setCustomMode(value === 'custom')
              if (value !== 'custom') {
                setDraft(value)
                if (value !== defaultExecutable) setCustomPath(value)
              }
            }}
          >
            <RadioGroup.Item asChild value={defaultExecutable}>
              <button
                type="button"
                className={optionClassName}
                aria-describedby={
                  automaticUnavailable || automaticError
                    ? `automatic-error-${cliId}`
                    : undefined
                }
              >
                <span className="min-w-0 flex-1 space-y-1">
                  <span className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
                    <span className="font-medium">
                      {t('executables.autoDetect')}
                    </span>
                    <span className="font-mono text-xs text-muted-foreground">
                      {defaultExecutable}
                    </span>
                  </span>
                  <span
                    className={cn(
                      'block truncate text-xs text-muted-foreground',
                      automaticPath && 'font-mono select-text',
                    )}
                    title={automaticPath || undefined}
                  >
                    {automaticPath || t('executables.resolveFromPath')}
                  </span>
                  {automaticPath && (
                    <span className="block text-xs text-muted-foreground">
                      {executableOrigin(automaticPath)}
                    </span>
                  )}
                  {(automaticUnavailable || automaticError) && (
                    <span
                      id={`automatic-error-${cliId}`}
                      role={automaticError ? 'alert' : undefined}
                      className={cn(
                        'block wrap-anywhere text-xs select-text',
                        automaticError ? 'text-danger' : 'text-warning',
                      )}
                    >
                      {automaticError || t('executables.autoUnavailable')}
                    </span>
                  )}
                </span>
                <SelectionIndicator />
              </button>
            </RadioGroup.Item>
            {available.map((candidate) => (
              <RadioGroup.Item
                key={candidate.path}
                asChild
                value={candidate.path}
              >
                <button type="button" className={optionClassName}>
                  <span className="min-w-0 flex-1 space-y-1">
                    <span className="block break-all font-mono text-xs text-foreground select-text">
                      {candidate.path}
                    </span>
                    <span className="block text-xs text-muted-foreground">
                      {executableOrigin(candidate.path)}
                    </span>
                  </span>
                  <SelectionIndicator />
                </button>
              </RadioGroup.Item>
            ))}
            {scan.result && !scan.loading && available.length === 0 && (
              <p className="px-3.5 py-1 text-xs text-muted-foreground">
                {t('executables.noneFound')}
              </p>
            )}
            {unavailable.length > 0 && (
              <Collapsible.Root
                open={unavailableOpen}
                onOpenChange={setUnavailableOpen}
              >
                <Collapsible.Trigger asChild>
                  <button
                    type="button"
                    className="group flex w-full cursor-pointer items-center gap-1.5 rounded-md px-3.5 py-2 text-left text-xs text-muted-foreground transition-interactive outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring"
                  >
                    <ChevronRight
                      aria-hidden="true"
                      className="size-3.5 shrink-0 transition-disclosure group-data-[state=open]:rotate-90"
                    />
                    {t('executables.unavailableHidden', {
                      count: unavailable.length,
                    })}
                  </button>
                </Collapsible.Trigger>
                <Collapsible.Content className="animate-collapse">
                  <ul className="space-y-3 px-3.5 pt-1 pb-3 text-xs text-muted-foreground">
                    {unavailable.map((candidate) => (
                      <li key={candidate.path} className="space-y-1">
                        <p className="break-all font-mono select-text">
                          {candidate.path}
                        </p>
                        <p className="line-clamp-2 wrap-anywhere select-text">
                          {candidate.detail.replace(/\s+/g, ' ').trim() ||
                            t('executables.startupFailed')}
                        </p>
                      </li>
                    ))}
                  </ul>
                </Collapsible.Content>
              </Collapsible.Root>
            )}
            {scan.result?.truncated && (
              <p className="px-3.5 py-1 text-xs text-muted-foreground">
                {t('executables.limit')}
              </p>
            )}
            <Collapsible.Root
              open={customSelected}
              className={cn(
                'rounded-lg border border-border bg-surface transition-interactive',
                customSelected && 'border-brand bg-selected/60',
              )}
            >
              <RadioGroup.Item asChild value="custom">
                <button
                  type="button"
                  aria-controls={customInputId}
                  aria-expanded={customSelected}
                  className={cn(
                    optionClassName,
                    'border-0 bg-transparent data-[state=checked]:bg-transparent data-[state=checked]:hover:bg-transparent',
                  )}
                >
                  <span className="flex-1 font-medium">
                    {t('executables.customPath')}
                  </span>
                  <SelectionIndicator />
                </button>
              </RadioGroup.Item>
              <Collapsible.Content
                id={customInputId}
                className="animate-collapse"
              >
                <div className="px-3.5 pb-3.5">
                  <Input
                    value={customPath}
                    disabled={disabled || validating}
                    spellCheck={false}
                    autoComplete="off"
                    autoCapitalize="none"
                    placeholder={`/usr/local/bin/${defaultExecutable}`}
                    aria-label={t('executables.customPath')}
                    aria-invalid={!!validationError}
                    onKeyDown={(event) => {
                      if (
                        event.key === 'Enter' &&
                        !event.nativeEvent.isComposing
                      ) {
                        event.preventDefault()
                        void confirm()
                      }
                    }}
                    aria-describedby={
                      validationError ? `custom-error-${cliId}` : undefined
                    }
                    className="font-mono text-xs"
                    onChange={(event) => {
                      setValidationError(undefined)
                      setCustomMode(true)
                      setCustomPath(event.target.value)
                    }}
                  />
                  {customSelected && validationError && (
                    <p
                      id={`custom-error-${cliId}`}
                      role="alert"
                      className="mt-2 wrap-anywhere text-xs text-danger select-text"
                    >
                      {validationError}
                    </p>
                  )}
                </div>
              </Collapsible.Content>
            </Collapsible.Root>
          </RadioGroup.Root>
        </div>
        <div className="flex shrink-0 justify-end gap-2 border-t border-border px-5 py-3.5">
          <Dialog.Close asChild>
            <Button type="button" size="sm" variant="outline">
              {t('common.cancel')}
            </Button>
          </Dialog.Close>
          <Button
            type="button"
            size="sm"
            disabled={disabled || scan.loading || validating || !nextValue}
            onClick={() => void confirm()}
          >
            {validating && <LoaderCircle aria-hidden="true" className="spin" />}
            {t(validating ? 'executables.validating' : 'executables.confirm')}
          </Button>
        </div>
      </ContentDialog>
    </Dialog.Root>
  )
}
