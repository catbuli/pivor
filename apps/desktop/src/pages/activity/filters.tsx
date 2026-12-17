import { useI18n } from '@/i18n'
import { useState, type RefObject } from 'react'
import { Folder, RotateCcw, Search, X } from 'lucide-react'
import { Popover } from 'radix-ui'
import type { CliId, TaskKind } from '@/bindings'
import type { Filters, StatusFilter } from '@/lib/session-rows'
import { SegmentedControl } from '@/ui/components/segmented-control'
import { Button } from '@/ui/components/button'
import { Input } from '@/ui/components/input'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import { cliNames } from '@/lib/cli-labels'
import { pathName } from '@/lib/task-labels'
import { cn } from '@/lib/utils'

export function TaskActivityFilters({
  searchRef,
  kind,
  onKindChange,
  agentOptions,
  filters,
  query,
  setQuery,
  setComposing,
  status,
  setStatus,
  activeCount,
  directoryOpen,
  setDirectoryOpen,
  applyFilters,
  showDetail,
  reset,
}: {
  searchRef: RefObject<HTMLInputElement | null>
  kind: TaskKind
  onKindChange: (kind: TaskKind) => void
  agentOptions: ReadonlyMap<string, string>
  filters: Filters
  query: string
  setQuery: (query: string) => void
  setComposing: (composing: boolean) => void
  status: StatusFilter
  setStatus: (status: StatusFilter) => void
  activeCount: number
  directoryOpen: boolean
  setDirectoryOpen: (open: boolean) => void
  applyFilters: (patch: Partial<Filters>) => void
  showDetail: boolean
  reset: () => void
}) {
  const { t } = useI18n()
  const [directory, setDirectory] = useState('')
  const clearQuery = () => {
    setQuery('')
    if (filters.query) applyFilters({ query: null })
  }
  return (
    <div
      className={cn(
        'flex min-w-0 flex-wrap items-center gap-2 max-workspace:pb-2.5',
        showDetail && 'max-workspace:hidden',
      )}
    >
      <SegmentedControl
        label={t('history.taskKind')}
        value={kind}
        options={[
          { id: 'standard', label: t('history.standardTasks') },
          { id: 'context_summary', label: t('history.systemTasks') },
        ]}
        onChange={onKindChange}
      />
      <SegmentedControl<StatusFilter>
        label={t('filters.status')}
        value={status}
        options={[
          { id: 'all', label: t('filters.all') },
          { id: 'active', label: t('filters.active', { count: activeCount }) },
        ]}
        onChange={setStatus}
      />
      <form
        role="search"
        className="group relative ml-auto w-48 min-w-24 max-w-full max-workspace:flex-1 lg:w-60 xl:w-72"
        onSubmit={(event) => {
          event.preventDefault()
          const queryValue = query.trim() || null
          if (queryValue !== filters.query) applyFilters({ query: queryValue })
        }}
      >
        <Search
          className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground"
          strokeWidth={1.75}
          aria-hidden="true"
        />
        <Input
          ref={searchRef}
          aria-label={t('filters.searchPlaceholder')}
          placeholder={t('filters.searchPlaceholder')}
          value={query}
          maxLength={64}
          className={cn(
            'h-7 pl-7 text-ellipsis lg:placeholder-shown:pr-12 lg:focus:placeholder-shown:pr-2',
            query && 'pr-7',
          )}
          onChange={(event) => setQuery(event.target.value)}
          onCompositionStart={() => setComposing(true)}
          onCompositionEnd={() => setComposing(false)}
          onKeyDown={(event) => {
            if (
              event.key === 'Escape' &&
              !event.nativeEvent.isComposing &&
              query
            ) {
              event.preventDefault()
              clearQuery()
            }
          }}
        />
        {!query && (
          <kbd
            aria-hidden="true"
            className="pointer-events-none absolute top-1/2 right-2 hidden -translate-y-1/2 font-sans text-xs text-muted-foreground group-focus-within:invisible lg:block"
          >
            {navigator.userAgent.includes('Macintosh') ? '⌘F' : 'Ctrl F'}
          </kbd>
        )}
        {query && (
          <Button
            type="button"
            preset="ghost"
            size="icon-xs"
            className="absolute top-0.5 right-0.5 text-muted-foreground"
            aria-label={t('filters.clearSearch')}
            title={t('filters.clearSearch')}
            onClick={() => {
              searchRef.current?.focus()
              clearQuery()
            }}
          >
            <X />
          </Button>
        )}
      </form>
      <div className="w-32 min-w-28 max-w-full">
        <NativeSelect
          size="sm"
          className="text-ellipsis"
          aria-label={t('filters.byCli')}
          title={
            filters.cli_id ? cliNames[filters.cli_id] : t('filters.allClis')
          }
          value={filters.cli_id ?? ''}
          onChange={(event) =>
            applyFilters({
              cli_id: (event.target.value || null) as CliId | null,
            })
          }
        >
          <NativeSelectOption value="">
            {t('filters.allClis')}
          </NativeSelectOption>
          {Object.entries(cliNames).map(([id, name]) => (
            <NativeSelectOption key={id} value={id}>
              {name}
            </NativeSelectOption>
          ))}
        </NativeSelect>
      </div>
      {kind === 'standard' && (agentOptions.size > 0 || filters.agent_id) && (
        <div className="w-32 min-w-28 max-w-full">
          <NativeSelect
            size="sm"
            className="text-ellipsis"
            aria-label={t('filters.byAgent')}
            title={
              filters.agent_id
                ? (agentOptions.get(filters.agent_id) ?? filters.agent_id)
                : t('filters.allAgents')
            }
            value={filters.agent_id ?? ''}
            onChange={(event) =>
              applyFilters({
                agent_id: event.target.value || undefined,
              })
            }
          >
            <NativeSelectOption value="">
              {t('filters.allAgents')}
            </NativeSelectOption>
            {filters.agent_id && !agentOptions.has(filters.agent_id) && (
              <NativeSelectOption value={filters.agent_id}>
                {filters.agent_id}
              </NativeSelectOption>
            )}
            {[...agentOptions].map(([id, name]) => (
              <NativeSelectOption key={id} value={id}>
                {name}
              </NativeSelectOption>
            ))}
          </NativeSelect>
        </div>
      )}
      <Popover.Root
        open={directoryOpen}
        onOpenChange={(open) => {
          setDirectoryOpen(open)
          if (open) setDirectory(filters.cwd ?? '')
        }}
      >
        <Popover.Trigger asChild>
          <Button
            type="button"
            preset={filters.cwd ? 'secondary' : 'ghost'}
            size={filters.cwd ? 'sm' : 'icon-sm'}
            className={cn(filters.cwd && 'max-w-28 bg-selected text-primary')}
            title={filters.cwd ?? t('filters.byDirectory')}
            aria-label={
              filters.cwd
                ? t('filters.currentDirectory', { path: filters.cwd })
                : t('filters.byDirectory')
            }
          >
            <Folder strokeWidth={1.75} />
            {filters.cwd && (
              <span className="truncate workspace:max-lg:hidden">
                {pathName(filters.cwd) || filters.cwd}
              </span>
            )}
          </Button>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Content
            align="end"
            sideOffset={8}
            className="z-30 w-60 max-w-(--radix-popover-content-available-width) origin-(--radix-popover-content-transform-origin) animate-popover-in rounded-xl border border-[var(--hairline-strong,var(--line))] bg-[var(--surface-raised,var(--surface))] p-4 text-foreground shadow-floating"
          >
            <form
              className="space-y-3"
              onSubmit={(event) => {
                event.preventDefault()
                const cwd = directory.trim() || null
                if (cwd !== filters.cwd) applyFilters({ cwd })
                setDirectoryOpen(false)
              }}
            >
              <label
                className="block text-xs font-medium"
                htmlFor="activity-cwd"
              >
                {t('common.workingDirectory')}
              </label>
              <Input
                id="activity-cwd"
                placeholder={t('filters.pathPlaceholder')}
                value={directory}
                maxLength={1024}
                onChange={(event) => setDirectory(event.target.value)}
              />
              <div className="flex justify-end gap-2">
                {filters.cwd && (
                  <Button
                    type="button"
                    preset="ghost"
                    size="xs"
                    onClick={() => {
                      applyFilters({ cwd: null })
                      setDirectoryOpen(false)
                    }}
                  >
                    {t('filters.clearDirectory')}
                  </Button>
                )}
                <Button type="submit" size="xs">
                  {t('filters.apply')}
                </Button>
              </div>
            </form>
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>
      {(filters.cwd ||
        filters.cli_id ||
        filters.agent_id ||
        status !== 'all') && (
        <Button
          type="button"
          preset="ghost"
          size="icon-sm"
          aria-label={t('filters.reset')}
          title={t('filters.reset')}
          onClick={reset}
        >
          <RotateCcw strokeWidth={1.75} />
        </Button>
      )}
    </div>
  )
}
