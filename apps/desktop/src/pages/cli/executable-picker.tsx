import { useI18n } from '@/i18n'
import {
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import {
  Check,
  ChevronRight,
  LoaderCircle,
  RefreshCw,
  Settings2,
} from 'lucide-react'
import { Collapsible, Dialog, RadioGroup } from 'radix-ui'
import { errorMessage } from '@/api'
import type { CliId } from '@/bindings'
import { checkExecutable, scanExecutables } from '@/lib/executable-scan'
import {
  cliDefaultExecutables,
  cliNames,
  executableCheckDetail,
  executableChoices,
  executableMode,
  executableOrigin,
  isPinnedExecutable,
  selectableExecutable,
  selectedExecutable,
} from '@/lib/cli-labels'
import { cn } from '@/lib/utils'
import { useToast } from '@/lib/use-toast'
import { ContentDialog } from '@/components/shared/content-dialog'
import { Button } from '@/ui/components/button'
import { Input } from '@/ui/components/input'
import { SettingRow } from '@/components/shared/setting-row'
import { StatusBadge } from '@/ui/components/status-badge'

type CliExecutablePickerProps = {
  cliId: CliId
  executable: string
  resolvedPath?: string | null
  bundledApp?: string | null
  issue?: ReactNode
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onSelect: (path: string, resolvedPath: string) => void
}

type ScanState = {
  loading: boolean
  result?: ReturnType<typeof executableChoices>
  error?: string
}

const optionClassName =
  'flex w-full cursor-pointer items-center gap-3 rounded-lg border border-border bg-surface px-3.5 py-2.5 text-left transition-interactive outline-none hover:bg-accent/60 focus-visible:ring-3 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50 data-[state=checked]:border-brand data-[state=checked]:bg-selected/60 data-[state=checked]:hover:bg-selected/60'

function initialFocus(group: HTMLDivElement | null) {
  return (
    group?.querySelector<HTMLButtonElement>(
      '[role="radio"][data-state="checked"]:enabled',
    ) ?? group?.querySelector<HTMLButtonElement>('button:enabled')
  )
}

function SelectionIndicator() {
  return (
    <span className="flex size-4 shrink-0 items-center justify-center rounded-full border border-input bg-surface">
      <RadioGroup.Indicator className="flex size-4 shrink-0 items-center justify-center rounded-full bg-brand text-surface">
        <Check aria-hidden="true" className="size-3" />
      </RadioGroup.Indicator>
    </span>
  )
}

export function ExecutablePicker({
  cliId,
  executable,
  resolvedPath,
  bundledApp,
  issue,
  disabled,
  onEnvironmentChanged,
  onSelect,
}: CliExecutablePickerProps) {
  const { t } = useI18n()
  const notify = useToast()
  const defaultExecutable = cliDefaultExecutables[cliId]
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState(executable)
  const [customPath, setCustomPath] = useState('')
  const [customMode, setCustomMode] = useState(false)
  const [unavailableOpen, setUnavailableOpen] = useState<boolean>()
  const [scan, setScan] = useState<ScanState>({ loading: false })
  const [validating, setValidating] = useState(false)
  const [validationError, setValidationError] = useState<string>()
  const generation = useRef(0)
  const options = useRef<HTMLDivElement>(null)
  const scanStatus = useRef<HTMLParagraphElement>(null)
  const customInputId = `custom-path-${cliId}`
  const { preferred, available = [], unavailable = [] } = scan.result ?? {}
  const currentPath =
    executable === defaultExecutable ? preferred?.path : executable
  const showFailures =
    !available.length ||
    unavailable.some((item) => item.path === currentPath || item.path === draft)
  const selected = selectedExecutable(cliId, draft, scan.result)
  const customSelected =
    customMode || (draft !== defaultExecutable && !selected && !scan.loading)
  const selectedValue = customSelected ? 'custom' : (selected?.path ?? '')
  const busy = disabled || scan.loading || validating
  const canConfirm =
    !busy &&
    (customSelected
      ? !!customPath.trim()
      : !scan.error &&
        !!selected &&
        selectableExecutable(selected) &&
        selected.path !== executable)

  useLayoutEffect(() => {
    if (open && !scan.loading && document.activeElement === scanStatus.current)
      initialFocus(options.current)?.focus()
  }, [open, scan.loading])

  useEffect(
    () => () => {
      generation.current += 1
    },
    [],
  )

  const discover = async (rescan = false) => {
    const current = ++generation.current
    setScan((previous) => ({
      loading: true,
      result: rescan ? previous.result : undefined,
    }))
    setUnavailableOpen(undefined)
    setValidationError(undefined)
    try {
      await scanExecutables(
        cliId,
        executable,
        () => current === generation.current,
        (scan) => setScan({ loading: false, result: executableChoices(scan) }),
      )
    } catch (error) {
      if (current === generation.current)
        setScan({ loading: false, error: errorMessage(error) })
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
      void discover()
    } else {
      generation.current += 1
      void onEnvironmentChanged()
    }
  }

  const pin = (path: string) => {
    onSelect(path, path)
    changeOpen(false)
  }

  const choosePath = (path: string) => {
    setValidationError(undefined)
    setCustomMode(false)
    setDraft(path)
    setCustomPath(path)
  }

  const confirm = async () => {
    if (!canConfirm) return
    if (!customSelected && selected) {
      pin(selected.path)
      return
    }
    const current = generation.current
    setValidating(true)
    setValidationError(undefined)
    try {
      const resolved = await checkExecutable(cliId, customPath.trim())
      if (current !== generation.current) return
      if (!resolved) {
        setValidationError(t('executables.notFound'))
        return
      }
      if (!selectableExecutable(resolved)) {
        setValidationError(executableCheckDetail(resolved.detail))
        return
      }
      const seconds = resolved.startup_timeout_secs
      if (seconds != null)
        notify({
          tone: 'warning',
          message: () => t('executables.versionTimeout', { seconds }),
        })
      pin(resolved.path)
    } catch (error) {
      if (current === generation.current)
        setValidationError(errorMessage(error))
    } finally {
      if (current === generation.current) setValidating(false)
    }
  }

  return (
    <Dialog.Root open={open} onOpenChange={changeOpen}>
      <SettingRow
        title={t('cli.path')}
        description={
          <div className="space-y-1">
            <p className="flex flex-wrap items-baseline gap-x-2 select-text">
              <span>{executableMode(cliId, executable)}</span>
              <code className="min-w-0">{resolvedPath || executable}</code>
            </p>
            {bundledApp && (
              <p>{t('executables.usingBundledApp', { app: bundledApp })}</p>
            )}
            {issue}
          </div>
        }
      >
        <Dialog.Trigger asChild>
          <Button type="button" preset="outline" size="sm" disabled={disabled}>
            <Settings2 />
            {t(
              !resolvedPath && executable !== defaultExecutable
                ? 'executables.findAgain'
                : 'executables.change',
            )}
          </Button>
        </Dialog.Trigger>
      </SettingRow>
      <ContentDialog
        title={t('executables.title', { cli: cliNames[cliId] })}
        description={t(
          isPinnedExecutable(executable)
            ? 'executables.pinnedHint'
            : 'executables.selectionHint',
        )}
        aria-busy={validating}
        actions={
          <Button
            type="button"
            size="icon-sm"
            preset="ghost"
            disabled={busy}
            aria-label={t('executables.rescan')}
            title={t('executables.rescan')}
            onClick={() => void discover(true)}
          >
            <RefreshCw
              aria-hidden="true"
              className={cn(scan.loading && 'spin')}
            />
          </Button>
        }
        onOpenAutoFocus={(event) => {
          const target =
            (scan.loading ? null : initialFocus(options.current)) ??
            scanStatus.current
          if (target) {
            event.preventDefault()
            target.focus()
          }
        }}
      >
        <div className="min-h-0 space-y-3 overflow-y-auto border-t border-border p-5">
          <p
            ref={scanStatus}
            role="status"
            tabIndex={-1}
            className={
              scan.loading && !scan.result
                ? 'text-xs text-muted-foreground outline-none'
                : 'sr-only'
            }
          >
            {scan.loading ? t('common.scanning') : ''}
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
            disabled={disabled || validating || scan.loading}
            aria-label={t('executables.title', { cli: cliNames[cliId] })}
            aria-busy={scan.loading || validating}
            className="space-y-2"
            onValueChange={(value) => {
              if (value !== 'custom') return choosePath(value)
              setValidationError(undefined)
              setCustomMode(true)
            }}
          >
            {executable === defaultExecutable &&
              preferred &&
              !preferred.startup_checking &&
              !selectableExecutable(preferred) &&
              available.length > 0 && (
                <p
                  role="status"
                  className="wrap-anywhere text-xs text-warning select-text"
                >
                  {t('executables.preferredFailed')}
                </p>
              )}
            {available.map((candidate) => (
              <RadioGroup.Item
                key={candidate.path}
                value={candidate.path}
                aria-busy={candidate.startup_checking}
                className={optionClassName}
                onClick={() => {
                  if (
                    draft === defaultExecutable &&
                    candidate.path === selectedValue
                  )
                    choosePath(candidate.path)
                }}
              >
                <SelectionIndicator />
                <span className="min-w-0 flex-1 space-y-1">
                  <span className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
                    <code className="wrap-anywhere font-semibold">
                      {candidate.path.split(/[\\/]/).pop()}
                    </code>
                    <span className="wrap-anywhere text-xs text-muted-foreground">
                      {executableOrigin(candidate)}
                    </span>
                    {candidate.path === preferred?.path && (
                      <StatusBadge tone="muted">
                        {t('executables.preferred')}
                      </StatusBadge>
                    )}
                    {candidate.startup_checking && (
                      <span
                        className="inline-flex items-center gap-1 text-xs text-muted-foreground"
                        role="status"
                      >
                        <LoaderCircle
                          aria-hidden="true"
                          className="size-3 spin"
                        />
                        {t('cli.versionChecking')}
                      </span>
                    )}
                    {candidate.startup_timeout_secs != null && (
                      <StatusBadge tone="warning">
                        {t('executables.versionTimeout', {
                          seconds: candidate.startup_timeout_secs,
                        })}
                      </StatusBadge>
                    )}
                  </span>
                  <code className="block wrap-anywhere text-xs select-text">
                    {candidate.path}
                  </code>
                </span>
              </RadioGroup.Item>
            ))}
            {scan.result &&
              available.length === 0 &&
              unavailable.length === 0 && (
                <p role="status" className="text-xs text-muted-foreground">
                  {t('executables.noneFound')}
                </p>
              )}
            {unavailable.length > 0 && (
              <Collapsible.Root
                open={unavailableOpen ?? showFailures}
                onOpenChange={setUnavailableOpen}
                className="rounded-lg border border-border"
              >
                <Collapsible.Trigger asChild>
                  <button
                    type="button"
                    className="group flex w-full cursor-pointer items-center gap-3 rounded-lg px-3.5 py-2.5 text-left transition-interactive outline-none hover:bg-accent/60 focus-visible:ring-3 focus-visible:ring-ring"
                  >
                    <ChevronRight
                      aria-hidden="true"
                      className="size-4 shrink-0 text-muted-foreground transition-disclosure group-data-[state=open]:rotate-90"
                    />
                    <span className="font-medium">
                      {t('executables.unavailable', {
                        count: unavailable.length,
                      })}
                    </span>
                  </button>
                </Collapsible.Trigger>
                <Collapsible.Content className="animate-collapse">
                  <ul className="mx-3.5 text-xs">
                    {unavailable.map((candidate) => (
                      <li
                        key={candidate.path}
                        className="space-y-1 border-t border-border py-2.5 pl-7"
                      >
                        <div className="flex flex-wrap items-center gap-2 text-muted-foreground empty:hidden">
                          {executableOrigin(candidate)}
                          {candidate.path === preferred?.path && (
                            <StatusBadge tone="muted">
                              {t('executables.preferred')}
                            </StatusBadge>
                          )}
                        </div>
                        <code className="block wrap-anywhere select-text">
                          {candidate.path}
                        </code>
                        <p className="wrap-anywhere text-danger select-text">
                          {executableCheckDetail(candidate.detail)}
                        </p>
                      </li>
                    ))}
                  </ul>
                </Collapsible.Content>
              </Collapsible.Root>
            )}
            {scan.result?.truncated && (
              <p className="text-xs text-muted-foreground">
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
                  <SelectionIndicator />
                  <span className="flex flex-1 flex-wrap items-baseline gap-x-2">
                    <span className="font-medium">
                      {t('executables.customPath')}
                    </span>
                    <span className="text-xs text-muted-foreground">
                      {t('executables.customHint')}
                    </span>
                  </span>
                </button>
              </RadioGroup.Item>
              <Collapsible.Content
                id={customInputId}
                className="animate-collapse"
              >
                <div className="pr-3.5 pb-3.5 pl-10.5">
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
          {executable !== defaultExecutable && (
            <Button
              type="button"
              preset="ghost"
              size="sm"
              className="mr-auto"
              disabled={
                busy ||
                !!scan.error ||
                !preferred ||
                !selectableExecutable(preferred)
              }
              onClick={() => {
                if (!preferred || !selectableExecutable(preferred)) return
                onSelect(defaultExecutable, preferred.path)
                changeOpen(false)
              }}
            >
              {t('executables.restoreDefault')}
            </Button>
          )}
          <Dialog.Close asChild>
            <Button type="button" size="sm" preset="outline">
              {t('common.cancel')}
            </Button>
          </Dialog.Close>
          <Button
            type="button"
            size="sm"
            disabled={!canConfirm}
            onClick={() => void confirm()}
          >
            {validating && <LoaderCircle aria-hidden="true" className="spin" />}
            {t(validating ? 'cli.versionChecking' : 'executables.confirm')}
          </Button>
        </div>
      </ContentDialog>
    </Dialog.Root>
  )
}
