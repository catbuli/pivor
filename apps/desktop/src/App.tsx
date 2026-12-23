import { translate, useI18n } from '@/i18n'
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import { LoaderCircle, Plug, RefreshCw } from 'lucide-react'
import { listen } from '@tauri-apps/api/event'
import { api, errorMessage, subscribeServiceLogStream } from './api'
import type { CliId, TaskRecord } from './bindings'
import { AppSidebar } from '@/components/app-sidebar'
import { CliLogo } from '@/components/cli-logo'
import { EmptyState } from '@/ui/components/empty-state'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { PageHeader } from '@/components/shared/page-header'
import { PageShell } from '@/components/shared/page-shell'
import { StatusBadge } from '@/ui/components/status-badge'
import { ToastViewport } from '@/components/shared/toast-viewport'
import { UpdateDialog } from '@/components/update-dialog'
import { CliPage } from '@/pages/cli/page'
import { AgentsPage } from '@/pages/agents/page'
import { useCliLogin } from '@/pages/cli/use-cli-login'
import { DashboardPage } from '@/pages/dashboard/page'
import { useServiceStartup } from '@/components/service-startup'
import { SettingsPage } from '@/pages/settings/page'
import { ActivityPage, type ActivityPageHandle } from '@/pages/activity/page'
import { Alert, AlertTitle, AlertDescription } from '@/ui/components/alert'
import { Button } from '@/ui/components/button'
import { ScrollArea } from '@/ui/components/scroll-area'
import { Switch } from '@/ui/components/switch'
import {
  cliAccountAuth,
  cliState,
  cliIds,
  cliNames,
  detectedCliIds,
} from '@/lib/cli-labels'
import { isTaskActive } from '@/lib/task-labels'
import { maxAntigravityDomains } from '@/lib/cli-permissions'
import type { DashboardAlert, TaskTarget } from '@/lib/dashboard-alerts'
import { useServiceSettings } from '@/lib/use-service-settings'
import { useDesktopShortcuts } from '@/lib/use-desktop-shortcuts'
import { startTaskUpdates } from '@/lib/task-updates'
import { inactivityDuration } from '@/lib/task-progress'
import { observeDesktopNavigation } from '@/lib/desktop-navigation'
import {
  navigationAction,
  routeKey,
  type Route,
  type SettingsTab,
} from '@/navigation'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { useAnimatedPresence } from '@/lib/use-animated-presence'
import {
  checkClientUpdates,
  hasUpdateNotice,
  useClientUpdates,
} from '@/lib/client-updates'

const TopologyPage = lazy(() =>
  import('@/pages/topology/page').then(({ TopologyPage }) => ({
    default: TopologyPage,
  })),
)

export function App() {
  const { t } = useI18n()
  const updateState = useClientUpdates()
  const { autoCheck } = updateState
  const startupUpdateChecked = useRef(false)
  const settingsButton = useRef<HTMLButtonElement>(null)
  const [route, setRoute] = useState<Route>({ page: 'dashboard' })
  const lastSettingsTab = useRef<SettingsTab>('preferences')
  const { page } = route
  const cliId = page === 'cli' ? route.cliId : undefined
  const settingsTab = page === 'settings' ? route.tab : undefined
  const pageViewport = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (settingsTab) lastSettingsTab.current = settingsTab
    pageViewport.current?.scrollTo({ top: 0 })
  }, [page, cliId, settingsTab])
  const [undetectedOpen, setUndetectedOpen] = useState(false)
  const notify = useToast()
  const cliLogin = useCliLogin()
  const [mountedAt] = useState(Date.now)
  const [activityRefreshKey, setActivityRefreshKey] = useState(0)
  const tasks = useTaskQuery(api.tasks, activityRefreshKey, 'active')
  const activeTaskProps = {
    tasks: tasks.value,
    taskError: tasks.error,
    retryTasks: tasks.retry,
  }
  const businessTasks =
    tasks.value?.filter((task) => task.kind !== 'context_summary') ?? null
  const [cancelling, setCancelling] = useState<string | null>(null)
  const invalidateNavigation = useRef<(() => void) | null>(null)
  const openTaskKey = useRef(0)
  const [openTask, setOpenTask] = useState<{
    sessionId: string
    taskId?: string
    kind?: TaskTarget['kind']
    alert?: DashboardAlert
    key: number
  } | null>(null)
  const {
    snapshot,
    form,
    setForm,
    connectionError,
    loading,
    saving,
    dirty,
    conflict,
    saveError,
    invalidWorkspace,
    invalidInactivity,
    invalidAntigravityDomains,
    refresh,
    connections,
    changeCli,
    setAgents,
    save,
    revert,
  } = useServiceSettings()
  const startup = useServiceStartup(() => {
    void connections.scan(false, false)
    setActivityRefreshKey((key) => key + 1)
  })
  const [pendingNavigation, setPendingNavigation] = useState<
    (() => void) | null
  >(null)
  const blocked = saving || !!pendingNavigation
  const navigationState = useRef({ route, dirty, blocked })
  useLayoutEffect(() => {
    navigationState.current = { route, dirty, blocked }
  }, [route, dirty, blocked])
  const navigate = useCallback((next: Route, onEnter?: () => void) => {
    const action = navigationAction(navigationState.current, next)
    if (action === 'stay') return
    invalidateNavigation.current?.()
    const enter = () => {
      setOpenTask(null)
      setRoute(next)
      onEnter?.()
    }
    if (action === 'confirm') setPendingNavigation(() => enter)
    else enter()
  }, [])
  const openSettings = (tab = lastSettingsTab.current) => {
    navigate({ page: 'settings', tab })
  }
  const openActivity = useCallback(
    (task?: Omit<TaskTarget, 'id'> & { id?: string }) => {
      navigate({ page: 'activity' }, () => {
        if (!task) return
        setOpenTask({
          sessionId: task.session_id,
          taskId: task.id,
          kind: task.kind,
          alert: task.alert,
          key: ++openTaskKey.current,
        })
      })
    },
    [navigate],
  )
  const taskActivity = useRef<ActivityPageHandle>(null)
  const detectedIds = detectedCliIds(snapshot?.clis, connections.clients)
  const navigationIds = cliIds.filter(
    (id) =>
      detectedIds.includes(id) ||
      connections.clients.some((client) => client.id === id && client.detected),
  )
  const undetectedIds = cliIds.filter((id) => !navigationIds.includes(id))
  const firstDetected = useRef<CliId | undefined>(undefined)
  firstDetected.current = detectedIds[0]
  const navigationClients = useRef(connections.clients)
  navigationClients.current = connections.clients

  useEffect(() => {
    if (!api.native || !autoCheck || startupUpdateChecked.current) return
    const timer = setTimeout(() => {
      startupUpdateChecked.current = true
      void checkClientUpdates(true)
    }, 3000)
    return () => clearTimeout(timer)
  }, [autoCheck])
  useEffect(
    () =>
      subscribeServiceLogStream((entry) => {
        if (
          entry.level !== 'error' ||
          !(Date.parse(entry.timestamp) > mountedAt)
        )
          return
        notify({
          tone: 'error',
          target: entry.target,
          message: entry.message,
          action: api.native
            ? {
                label: 'logs.view',
                run: () => {
                  void api.openServiceLog().catch((error) =>
                    notify({
                      tone: 'error',
                      message: () =>
                        translate('logs.openServiceFailed', {
                          error: errorMessage(error),
                        }),
                    }),
                  )
                },
              }
            : undefined,
        })
      }),
    [mountedAt, notify],
  )
  useEffect(() => {
    if (!api.native) return
    const navigationListener = observeDesktopNavigation(
      (onNavigation) => listen('desktop-navigation', onNavigation),
      api.takeNavigation,
      async (navigation, isCurrent) => {
        if (navigation.page === 'service') {
          navigate({ page: 'settings', tab: 'service' })
        } else if (navigation.page === 'dashboard') {
          navigate({ page: 'dashboard' })
        } else if (navigation.page === 'clis') {
          const value = await refresh()
          if (!isCurrent()) return
          const id = value
            ? detectedCliIds(value.clis, navigationClients.current)[0]
            : firstDetected.current
          navigate(id ? { page: 'cli', cliId: id } : { page: 'dashboard' })
        } else if (navigation.page === 'activity') {
          if (navigation.session_id) {
            openActivity({
              session_id: navigation.session_id,
              id: navigation.task_id ?? undefined,
            })
          } else if (navigation.task_id) {
            const task = await api.task(navigation.task_id)
            if (!isCurrent()) return
            openActivity(task)
          } else openActivity()
        }
        if (navigation.page !== 'clis') void refresh()
        setActivityRefreshKey((key) => key + 1)
      },
      (error) => notify({ tone: 'error', message: errorMessage(error) }),
    )
    invalidateNavigation.current = navigationListener.invalidate
    return () => {
      invalidateNavigation.current = null
      navigationListener.stop()
    }
  }, [navigate, notify, openActivity, refresh])

  const cancel = async (task: TaskRecord) => {
    setCancelling(task.id)
    try {
      const result = await api.cancel(task.id)
      await refresh()
      setActivityRefreshKey((key) => key + 1)
      notify({
        tone:
          result.state === 'interrupted'
            ? 'warning'
            : result.state === 'cancelled'
              ? 'success'
              : 'info',
        message: () =>
          result.state === 'interrupted'
            ? (result.error ?? translate('task.cancelInterrupted'))
            : result.state === 'cancelled'
              ? translate('task.cancelled')
              : translate('task.cancelRequested'),
      })
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
    } finally {
      setCancelling(null)
    }
  }
  const disabled = saving || !!connectionError
  const activeCount =
    businessTasks?.filter(({ state }) => isTaskActive(state)).length ?? 0
  const servicePage = page === 'settings' && settingsTab === 'service'
  const aboutPage = page === 'settings' && settingsTab === 'about'
  const selectedCli = form?.clis.find((cli) => cli.id === cliId)
  const selectedCliStatus = snapshot?.clis.find(
    (item) => item.config.id === selectedCli?.id,
  )
  const selectedCliState = selectedCli
    ? cliState(selectedCli, selectedCliStatus)
    : null
  const selectCli = (id: CliId, onEnter?: () => void) => {
    navigate({ page: 'cli', cliId: id }, () => {
      if (undetectedIds.includes(id)) setUndetectedOpen(true)
      onEnter?.()
    })
  }
  const accountAuthForCli = (id: CliId) =>
    cliAccountAuth(
      snapshot?.settings.clis.find((cli) => cli.id === id),
      snapshot?.clis.find(({ config }) => config.id === id),
    )
  const openCliAccount = (id: CliId) => {
    selectCli(id, () =>
      requestAnimationFrame(() => {
        const account = document.getElementById('zcode-account')
        account?.focus({ preventScroll: true })
        account?.scrollIntoView({ block: 'start' })
      }),
    )
  }
  const editWorkspaces = () => {
    navigate({ page: 'settings', tab: 'tasks' }, () =>
      requestAnimationFrame(() => {
        const field = document.getElementById('workspaces')
        field?.focus({ preventScroll: true })
        field?.scrollIntoView({ block: 'center' })
      }),
    )
  }
  useEffect(
    () =>
      startTaskUpdates((event) => {
        const notice = event.notice
        if (notice?.kind !== 'inactivity' || event.kind === 'context_summary')
          return
        notify({
          tone: 'warning',
          target: cliNames[notice.cli_id],
          dedupeKey: `inactivity:${event.task_id}:${event.updated_at}`,
          message: () =>
            translate('task.inactivityWarning', {
              duration: inactivityDuration(notice.inactive_secs),
            }),
          action: {
            label: 'task.view',
            run: () =>
              openActivity({ id: event.task_id, session_id: event.session_id }),
          },
        })
      }),
    [notify, openActivity],
  )
  const scanDisabled =
    saving ||
    connections.scanning ||
    !!connections.installing ||
    !!connections.checking
  const settingsValidation = invalidInactivity
    ? t('storage.inactivityOrder')
    : invalidAntigravityDomains &&
      t(invalidAntigravityDomains, { max: maxAntigravityDomains })
  const saveDisabled =
    disabled || scanDisabled || conflict || !!settingsValidation
  const rescan = () => {
    if (scanDisabled) return
    void connections.scan(page === 'activity' || page === 'settings')
    setActivityRefreshKey((key) => key + 1)
  }

  useDesktopShortcuts({
    openSettings,
    refresh: scanDisabled ? undefined : rescan,
    focusSearch:
      page === 'activity'
        ? () => taskActivity.current?.focusSearch()
        : undefined,
  })

  const refreshAction = (
    <Button
      preset="ghost"
      size={page === 'activity' ? 'icon-sm' : 'sm'}
      type="button"
      onClick={rescan}
      disabled={scanDisabled}
      aria-label={t('connection.refresh')}
      title={t('connection.refresh')}
    >
      <RefreshCw
        className={connections.scanning ? 'spin' : ''}
        strokeWidth={1.75}
      />
      {page !== 'activity' && t('connection.refresh')}
    </Button>
  )
  const placeholder =
    loading && !snapshot ? (
      <EmptyState title={t('connection.connecting')} />
    ) : (
      <EmptyState
        preset="panel"
        title={t('connection.disconnected')}
        description={connectionError}
        icon={<Plug className="size-6" />}
        action={
          <div className="flex flex-wrap justify-center gap-2">
            <Button
              type="button"
              preset="outline"
              size="sm"
              onClick={() => openSettings('service')}
            >
              {t('connection.manage')}
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={scanDisabled}
              onClick={rescan}
            >
              {t('common.retry')}
            </Button>
          </div>
        }
      />
    )
  const feedback =
    connectionError &&
    !servicePage &&
    !aboutPage &&
    (snapshot ||
      page === 'activity' ||
      (page === 'settings' && settingsTab === 'preferences')) ? (
      <Alert
        preset="destructive"
        className="flex items-center justify-between gap-3"
      >
        <div className="min-w-0">
          <AlertTitle>{t('connection.failed')}</AlertTitle>
          <AlertDescription className="mt-1 wrap-anywhere select-text">
            {connectionError}
          </AlertDescription>
        </div>
        <Button
          type="button"
          size="sm"
          preset="outline"
          onClick={rescan}
          disabled={scanDisabled}
        >
          {t('common.retry')}
        </Button>
      </Alert>
    ) : null

  return (
    <div
      data-window-shell=""
      className="flex h-full overflow-hidden font-sans text-sm font-normal text-foreground tabular-nums antialiased"
    >
      <AppSidebar
        settingsButtonRef={settingsButton}
        updateAvailable={hasUpdateNotice(updateState)}
        route={route}
        snapshot={snapshot}
        clients={connections.scanError ? [] : connections.clients}
        detectedIds={navigationIds}
        undetectedIds={undetectedIds}
        undetectedOpen={undetectedOpen}
        setUndetectedOpen={setUndetectedOpen}
        activeCount={activeCount}
        loading={loading}
        connectionError={connectionError}
        scanDisabled={scanDisabled}
        scanning={connections.scanning}
        rescan={rescan}
        selectCli={selectCli}
        openSettings={() => openSettings()}
        openServiceSettings={() => openSettings('service')}
        onOverview={(id) => navigate({ page: id })}
      />

      <main className="flex min-h-0 min-w-0 flex-1 flex-col bg-background">
        {page !== 'activity' && page !== 'topology' && (
          <PageHeader
            title={
              page === 'dashboard'
                ? t('nav.dashboard')
                : page === 'agents'
                  ? t('nav.agents')
                  : page === 'settings'
                    ? t('nav.settings')
                    : cliNames[route.cliId]
            }
            left={selectedCli && <CliLogo cli={selectedCli.id} size="lg" />}
            badge={
              selectedCliState && (
                <StatusBadge tone={selectedCliState.tone}>
                  {selectedCliState.label}
                </StatusBadge>
              )
            }
            actions={
              selectedCli ? (
                <label
                  htmlFor={`enabled-${selectedCli.id}`}
                  className="flex h-7 items-center gap-2 text-xs text-muted-foreground"
                >
                  <span className="max-compact:hidden">
                    {t('cli.allowExecution')}
                  </span>
                  <Switch
                    id={`enabled-${selectedCli.id}`}
                    aria-label={t('cli.runWithCli', {
                      cli: cliNames[selectedCli.id],
                    })}
                    checked={selectedCli.enabled}
                    disabled={disabled}
                    onCheckedChange={(enabled) =>
                      changeCli(selectedCli.id, { enabled })
                    }
                  />
                </label>
              ) : page === 'settings' &&
                (settingsTab === 'preferences' || aboutPage) ? undefined : (
                refreshAction
              )
            }
          />
        )}
        {page === 'activity' ? (
          <ActivityPage
            ref={taskActivity}
            {...activeTaskProps}
            agents={snapshot?.settings.agents ?? []}
            refreshKey={activityRefreshKey}
            offline={!!connectionError}
            cancelling={cancelling}
            onCancel={cancel}
            onConfigure={() => selectCli(detectedIds[0] ?? 'codex')}
            accountAuthForCli={accountAuthForCli}
            onOpenCliAccount={openCliAccount}
            openTask={openTask}
            onOpenTaskHandled={(key) =>
              setOpenTask((current) => (current?.key === key ? null : current))
            }
            feedback={feedback}
            refreshAction={refreshAction}
          />
        ) : page === 'topology' ? (
          <Suspense
            fallback={
              <p role="status" className="p-4 text-muted-foreground">
                {t('common.loading')}
              </p>
            }
          >
            <TopologyPage
              snapshot={snapshot}
              clients={connections.scanError ? [] : connections.clients}
              {...activeTaskProps}
              offline={!!connectionError}
              onOpenTask={openActivity}
              onSelectCli={selectCli}
              onOpenAgents={() => navigate({ page: 'agents' })}
            />
          </Suspense>
        ) : (
          <ScrollArea
            key={cliId ?? page}
            viewportRef={pageViewport}
            className="min-h-0 flex-1"
            viewportClassName={page === 'settings' ? 'scroll-pt-14' : undefined}
          >
            <PageShell>
              {feedback}
              {page === 'settings' ? (
                <SettingsPage
                  tab={route.tab}
                  onTabChange={openSettings}
                  onStart={startup.start}
                  snapshot={snapshot}
                  settings={form}
                  disabled={disabled}
                  invalidWorkspace={invalidWorkspace && !conflict}
                  refreshKey={activityRefreshKey}
                  placeholder={placeholder}
                  onChange={(patch) =>
                    setForm((current) => current && { ...current, ...patch })
                  }
                  onChanged={() => {
                    void refresh()
                    setActivityRefreshKey((key) => key + 1)
                  }}
                />
              ) : snapshot && form ? (
                page === 'dashboard' ? (
                  <DashboardPage
                    snapshot={snapshot}
                    {...activeTaskProps}
                    tasks={businessTasks}
                    settings={form}
                    connections={connections}
                    detectedIds={detectedIds}
                    disabled={disabled}
                    offline={!!connectionError}
                    refreshKey={activityRefreshKey}
                    cancelling={cancelling}
                    onCliChange={changeCli}
                    onCliSelect={selectCli}
                    onSettings={openSettings}
                    onActivity={openActivity}
                    onCancel={cancel}
                  />
                ) : page === 'agents' ? (
                  <AgentsPage
                    settings={form}
                    savedSettings={snapshot.settings}
                    cliStatuses={snapshot.clis}
                    detectedIds={detectedIds}
                    disabled={disabled}
                    onEnvironmentChanged={connections.syncEnvironment}
                    onChangeAgents={setAgents}
                    onChangeContextSummary={(summary) =>
                      setForm(
                        (current) =>
                          current && { ...current, context_summary: summary },
                      )
                    }
                  />
                ) : selectedCli ? (
                  <CliPage
                    key={selectedCli.id}
                    cli={selectedCli}
                    status={selectedCliStatus}
                    connections={connections}
                    disabled={disabled}
                    login={cliLogin}
                    onCliChange={changeCli}
                  />
                ) : (
                  placeholder
                )
              ) : (
                placeholder
              )}
            </PageShell>
          </ScrollArea>
        )}
        <div className="relative shrink-0">
          {startup.dialog}
          <ToastViewport />
          <SettingsSaveBar key={routeKey(route)} dirty={dirty}>
            {conflict ? (
              <span
                className="min-w-0 flex-1 basis-52 text-warning"
                role="alert"
              >
                {t('settings.newer')}
              </span>
            ) : settingsValidation ? (
              <span
                className="min-w-0 flex-1 basis-52 text-danger"
                role="alert"
              >
                {settingsValidation}
              </span>
            ) : saveError ? (
              <span
                role="alert"
                className="min-w-0 max-h-20 flex-1 basis-52 overflow-auto wrap-anywhere text-danger select-text"
              >
                {t('settings.saveFailed', {
                  error: invalidWorkspace ? t('workspaces.invalid') : saveError,
                })}
                {invalidWorkspace && (
                  <Button
                    type="button"
                    preset="link"
                    size="xs"
                    onClick={editWorkspaces}
                  >
                    {t('workspaces.edit')}
                  </Button>
                )}
              </span>
            ) : (
              <span role="status">{t('settings.unsaved')}</span>
            )}
            <div className="ml-auto flex shrink-0 gap-2">
              <Button
                size="sm"
                preset="outline"
                type="button"
                disabled={saving}
                onClick={revert}
              >
                {t('settings.revert')}
              </Button>
              <Button
                size="sm"
                className="min-w-22"
                type="button"
                disabled={saveDisabled}
                onClick={() => void save()}
              >
                {saving && <LoaderCircle className="spin" />}
                {saving ? t('settings.saving') : t('settings.save')}
              </Button>
            </div>
          </SettingsSaveBar>
        </div>
      </main>
      <ConfirmDialog
        open={!!pendingNavigation}
        title={t('settings.unsaved')}
        description={
          conflict
            ? t('settings.newer')
            : settingsValidation || connectionError || t('settings.leavePrompt')
        }
        confirmLabel={t('settings.saveAndLeave')}
        confirmPreset="default"
        cancelLabel={t('common.cancel')}
        busyLabel={t('settings.saving')}
        busy={saving}
        disabled={saveDisabled}
        onClose={() => setPendingNavigation(null)}
        onConfirm={async () => {
          const saved = await save()
          setPendingNavigation(null)
          if (saved) pendingNavigation?.()
        }}
        secondaryAction={
          <Button
            type="button"
            size="sm"
            preset="outline"
            disabled={saving}
            onClick={() => {
              revert()
              setPendingNavigation(null)
              pendingNavigation?.()
            }}
          >
            {t('settings.discardAndLeave')}
          </Button>
        }
        onCloseAutoFocus={() => {
          const active =
            pageViewport.current?.querySelector<HTMLElement>(
              '[role="tab"][aria-selected="true"]',
            ) ??
            document.querySelector<HTMLElement>(
              '[data-window-sidebar] [aria-current="page"]',
            )
          active?.focus({ preventScroll: true })
        }}
      />
      <UpdateDialog
        dirty={dirty}
        saving={saving}
        onChangelogCloseAutoFocus={() => settingsButton.current?.focus()}
      />
    </div>
  )
}

function SettingsSaveBar({
  dirty,
  children,
}: {
  dirty: boolean
  children: ReactNode
}) {
  const saveBar = useAnimatedPresence<HTMLElement>(dirty)
  if (!saveBar.mounted) return null
  return (
    <footer
      {...saveBar.props}
      className="flex min-h-14 shrink-0 animate-bar-in flex-wrap items-center justify-between gap-2 border-t border-border bg-surface/95 px-6 py-2 text-xs text-muted-foreground shadow-floating backdrop-blur-md max-compact:px-4"
    >
      {children}
    </footer>
  )
}
