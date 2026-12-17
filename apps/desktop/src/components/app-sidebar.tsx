import { useI18n } from '@/i18n'
import { useLayoutEffect, useRef, type Ref } from 'react'
import {
  Activity,
  Bot,
  ChevronRight,
  LayoutDashboard,
  Orbit,
  RefreshCw,
  Settings as SettingsIcon,
} from 'lucide-react'
import { Collapsible } from 'radix-ui'
import type { Snapshot } from '@/api'
import type { CliId, McpClientStatus, Settings } from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { StatusDot } from '@/ui/components/status-badge'
import { Button } from '@/ui/components/button'
import { ScrollArea } from '@/ui/components/scroll-area'
import { cliNavigationState, cliNames } from '@/lib/cli-labels'
import { cn } from '@/lib/utils'
import type { Route } from '@/navigation'

const overviewPages = [
  { id: 'dashboard', label: 'nav.dashboard', icon: LayoutDashboard },
  { id: 'topology', label: 'nav.topology', icon: Orbit },
  { id: 'activity', label: 'nav.taskHistory', icon: Activity },
  { id: 'agents', label: 'nav.agents', icon: Bot },
] as const

export function AppSidebar({
  settingsButtonRef,
  updateAvailable,
  route,
  snapshot,
  form,
  clients,
  detectedIds,
  undetectedIds,
  undetectedOpen,
  setUndetectedOpen,
  activeCount,
  loading,
  connectionError,
  scanDisabled,
  scanning,
  rescan,
  selectCli,
  openSettings,
  openServiceSettings,
  onOverview,
}: {
  settingsButtonRef?: Ref<HTMLButtonElement>
  updateAvailable: boolean
  route: Route
  snapshot: Snapshot | null
  form: Settings | null
  clients: McpClientStatus[]
  detectedIds: CliId[]
  undetectedIds: CliId[]
  undetectedOpen: boolean
  setUndetectedOpen: (open: boolean) => void
  activeCount: number
  loading: boolean
  connectionError: string
  scanDisabled: boolean
  scanning: boolean
  rescan: () => void
  selectCli: (id: CliId) => void
  openSettings: () => void
  openServiceSettings: () => void
  onOverview: (id: (typeof overviewPages)[number]['id']) => void
}) {
  const { t } = useI18n()
  const { page } = route
  const selectedCliId = page === 'cli' ? route.cliId : undefined
  const sourceList = useRef<HTMLDivElement>(null)
  const selection = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const list = sourceList.current
    const indicator = selection.current
    if (!list || !indicator) return

    const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)')
    const sidebar = list.closest('[data-window-sidebar]') ?? list
    const containers = new Set([sidebar, list])
    const sizes = new Map<Element, string>()
    const sizeOf = (element: Element) => {
      const { width, height } = element.getBoundingClientRect()
      return `${width}:${height}`
    }
    let animation: Animation | undefined
    const cancelMovement = () => {
      if (!animation) return
      animation.onfinish = null
      animation.cancel()
      animation = undefined
    }

    const move = (animate = false) => {
      const canAnimate =
        animate &&
        !reducedMotion.matches &&
        !indicator.hidden &&
        sizes.get(sidebar) === sizeOf(sidebar) &&
        sizes.get(list) === sizeOf(list)
      for (const element of sizes.keys()) sizes.set(element, sizeOf(element))

      const item = list.querySelector<HTMLElement>('[aria-current="page"]')
      if (!item?.offsetHeight) {
        cancelMovement()
        indicator.hidden = true
        return
      }

      const itemTop = item.getBoundingClientRect().top
      const top = itemTop - list.getBoundingClientRect().top
      const transform = `translateY(${top}px)`
      const height = `${item.offsetHeight}px`
      if (
        canAnimate &&
        indicator.style.transform === transform &&
        indicator.style.height === height
      )
        return

      const delta = canAnimate
        ? indicator.getBoundingClientRect().top - itemTop
        : 0
      cancelMovement()
      indicator.hidden = false
      indicator.style.transform = transform
      indicator.style.height = height
      if (Math.abs(delta) < 0.5) return

      const styles = getComputedStyle(indicator)
      const duration = styles.getPropertyValue('--motion-duration-view').trim()
      const milliseconds =
        parseFloat(duration) * (duration.endsWith('ms') ? 1 : 1000)
      const easing = styles.getPropertyValue('--motion-ease-arrive').trim()
      const movement = indicator.animate(
        [{ transform: `translateY(${top + delta}px)` }, { transform }],
        {
          duration:
            Number.isFinite(milliseconds) && milliseconds >= 0
              ? milliseconds
              : 240,
          easing: easing || 'cubic-bezier(0.16, 1, 0.3, 1)',
        },
      )
      animation = movement
      movement.onfinish = () => {
        if (animation === movement) animation = undefined
      }
    }

    const resize = new ResizeObserver((entries) => {
      if (entries.some(({ target }) => sizes.get(target) !== sizeOf(target))) {
        move()
      }
    })
    const observe = () => {
      resize.disconnect()
      sizes.clear()
      for (const element of [
        ...containers,
        ...list.querySelectorAll('[data-nav-label]'),
      ]) {
        sizes.set(element, sizeOf(element))
        resize.observe(element)
      }
    }
    const mutations = new MutationObserver((records) => {
      if (records.some(({ type }) => type === 'childList')) observe()
      move(records.every(({ type }) => type === 'attributes'))
    })
    const settle = () => move()

    observe()
    move()
    mutations.observe(list, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['aria-current'],
    })
    reducedMotion.addEventListener('change', settle)

    return () => {
      resize.disconnect()
      mutations.disconnect()
      reducedMotion.removeEventListener('change', settle)
      cancelMovement()
    }
  }, [])
  const navItem = (selected: boolean) =>
    cn(
      'source-list-item relative flex h-9 w-full min-w-0 cursor-pointer items-center gap-2.5 rounded-lg px-2.5 text-left transition-interactive max-rail:justify-center max-rail:px-0',
      !selected && 'text-foreground hover:bg-nav-hover',
    )
  const navLabel = 'min-w-0 truncate max-rail:hidden'
  const navHeading =
    'flex h-7 items-center justify-between px-2.5 text-xs font-semibold text-muted-foreground max-rail:justify-center max-rail:px-0'
  const serviceOnline = !!snapshot && !connectionError
  const serviceConnecting = loading && !snapshot && !connectionError
  const serviceLabel = serviceOnline
    ? t('nav.serviceOnline')
    : serviceConnecting
      ? t('nav.connecting')
      : t('nav.serviceOffline')
  const serviceDescription = serviceOnline
    ? activeCount > 0
      ? t('nav.activeTasks', { count: activeCount })
      : snapshot.health.version
        ? `v${snapshot.health.version}`
        : t('nav.versionUnavailable')
    : serviceConnecting
      ? t('nav.connectingService')
      : t('nav.manageService')
  const serviceTitle = `${serviceLabel} · ${serviceDescription}`
  const renderCli = (id: CliId) => {
    const status = snapshot?.clis.find((item) => item.config.id === id)
    const config = form?.clis.find((item) => item.id === id) ?? status?.config
    const cli = cliNavigationState(
      config,
      status,
      clients.find((item) => item.id === id),
    )
    return (
      <button
        key={id}
        type="button"
        className={cn(
          navItem(selectedCliId === id),
          'max-compact:gap-1.5 rail:max-compact:px-1.5',
        )}
        aria-current={selectedCliId === id ? 'page' : undefined}
        aria-label={`${cliNames[id]}, ${cli.label}`}
        title={`${cliNames[id]} - ${cli.label}`}
        onClick={() => selectCli(id)}
      >
        <CliLogo cli={id} size="sm" />
        <span data-nav-label="" className={cn(navLabel, 'max-compact:text-xs')}>
          {cliNames[id]}
        </span>
        <span className="ml-auto flex shrink-0 justify-center max-rail:hidden">
          <StatusDot tone={cli.tone} />
        </span>
      </button>
    )
  }
  return (
    <aside
      data-window-sidebar=""
      className="relative flex h-full w-54 shrink-0 flex-col border-r border-border px-2.5 py-4 max-compact:w-46 max-rail:w-16"
    >
      <div
        data-window-drag-strip=""
        data-tauri-drag-region
        aria-hidden="true"
      />
      <div
        className="flex shrink-0 items-center gap-2.5 px-2 pb-4 text-wordmark font-semibold tracking-tight text-foreground max-rail:justify-center"
        data-tauri-drag-region="deep"
      >
        <img
          src="/favicon.svg"
          className="size-7 shrink-0"
          alt=""
          draggable={false}
        />
        <span className="max-rail:hidden">Pivor</span>
      </div>
      <ScrollArea
        className="-mx-1 min-h-0 flex-1"
        viewportClassName="[&>div]:p-1.5"
      >
        <div ref={sourceList} className="relative isolate flex flex-col gap-5">
          <div
            ref={selection}
            data-slot="nav-indicator"
            aria-hidden="true"
            hidden
            style={{ transition: 'none' }}
            className="pointer-events-none absolute inset-x-0 top-0 -z-10 rounded-lg bg-nav-selected"
          />
          <nav aria-label={t('nav.overview')} className="grid gap-0.5">
            <div className={cn(navHeading, 'max-rail:hidden')}>
              {t('nav.overview')}
            </div>
            {overviewPages.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                type="button"
                className={navItem(page === id)}
                aria-current={page === id ? 'page' : undefined}
                aria-label={t(label)}
                title={t(label)}
                onClick={() => onOverview(id)}
              >
                <Icon className="size-4.5 shrink-0" strokeWidth={1.75} />
                <span data-nav-label="" className={navLabel}>
                  {t(label)}
                </span>
                {id === 'activity' && activeCount > 0 && (
                  <span
                    data-nav-count=""
                    className="ml-auto rounded-full px-1.5 text-xs max-rail:hidden"
                  >
                    {activeCount}
                  </span>
                )}
              </button>
            ))}
          </nav>
          <nav aria-label={t('nav.localClis')} className="grid gap-0.5">
            <div className={navHeading}>
              <span className="max-rail:hidden">{t('nav.localClis')}</span>
              <Button
                type="button"
                preset="ghost"
                size="icon-xs"
                className="-mr-2 max-rail:mr-0"
                disabled={scanDisabled}
                onClick={rescan}
                aria-label={t('nav.rescanClis')}
                title={t('nav.rescanClis')}
              >
                <RefreshCw
                  className={scanning ? 'spin' : ''}
                  strokeWidth={1.75}
                />
              </Button>
            </div>
            {detectedIds.map(renderCli)}
            {undetectedIds.length > 0 && (
              <Collapsible.Root
                open={undetectedOpen}
                onOpenChange={setUndetectedOpen}
              >
                <Collapsible.Trigger asChild>
                  <button
                    type="button"
                    className={cn(navItem(false), 'group')}
                    aria-label={t('nav.undetected', {
                      count: undetectedIds.length,
                    })}
                    title={t('nav.undetected', { count: undetectedIds.length })}
                  >
                    <ChevronRight
                      className="size-3.5 shrink-0 transition-disclosure group-data-[state=open]:rotate-90"
                      strokeWidth={1.75}
                      aria-hidden="true"
                    />
                    <span data-nav-label="" className={navLabel}>
                      {t('nav.undetected', { count: undetectedIds.length })}
                    </span>
                  </button>
                </Collapsible.Trigger>
                <Collapsible.Content className="animate-collapse">
                  <div className="grid gap-0.5">
                    {undetectedIds.map(renderCli)}
                  </div>
                </Collapsible.Content>
              </Collapsible.Root>
            )}
          </nav>
        </div>
      </ScrollArea>
      <div className="flex shrink-0 items-center gap-1 border-t border-border pt-2.5 max-rail:flex-col">
        <button
          type="button"
          className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left transition-interactive hover:bg-nav-hover max-rail:size-8 max-rail:flex-none max-rail:justify-center max-rail:p-0"
          title={serviceTitle}
          aria-label={serviceTitle}
          onClick={openServiceSettings}
        >
          <span
            aria-hidden="true"
            className={cn(
              'size-2 shrink-0 rounded-full',
              serviceOnline
                ? 'bg-success-fill'
                : serviceConnecting
                  ? 'bg-warning'
                  : 'bg-danger',
            )}
          />
          <span
            role="status"
            className="flex min-w-0 flex-1 flex-col max-rail:hidden"
          >
            <span className="truncate text-xs leading-4 font-medium text-foreground">
              {serviceLabel}
            </span>
            <span className="truncate text-xs leading-4 text-muted-foreground tabular-nums">
              {serviceDescription}
            </span>
          </span>
        </button>
        <button
          ref={settingsButtonRef}
          type="button"
          className="source-list-item settings-shortcut relative flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-md text-foreground transition-interactive hover:bg-nav-hover"
          aria-current={page === 'settings' ? 'page' : undefined}
          aria-label={
            updateAvailable
              ? `${t('nav.settings')} · ${t('updates.available')}`
              : t('nav.settings')
          }
          title={
            updateAvailable
              ? `${t('nav.settings')} · ${t('updates.available')}`
              : t('nav.settings')
          }
          onClick={openSettings}
        >
          <SettingsIcon
            className="size-4.5"
            strokeWidth={1.75}
            aria-hidden="true"
          />
          {updateAvailable && (
            <span
              aria-hidden="true"
              className="absolute top-1 right-1 size-1.5 rounded-full bg-danger"
            />
          )}
        </button>
      </div>
    </aside>
  )
}
