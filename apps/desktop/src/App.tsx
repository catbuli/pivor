import { translate, useI18n } from '@/i18n'
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { LoaderCircle, Plug, RefreshCw } from 'lucide-react'
import { listen } from '@tauri-apps/api/event'
import { api, errorMessage, subscribeServiceLogStream } from './api'
import type { CliId, TaskRecord } from './bindings'
import { AppSidebar } from '@/components/app-sidebar'
import { CliLogo } from '@/components/cli-logo'
import { EmptyState } from '@/ui/components/empty-state'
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
import type { DashboardAlert, TaskTarget } from '@/lib/dashboard-alerts'
import { useServiceSettings } from '@/lib/use-service-settings'
import { useDesktopShortcuts } from '@/lib/use-desktop-shortcuts'
import { startTaskUpdates } from '@/lib/task-updates'
import { inactivityDuration } from '@/lib/task-progress'
import { observeDesktopNavigation } from '@/lib/desktop-navigation'
import type { Route, SettingsTab } from '@/navigation'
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
  const navigateToSettings = useCallback((tab = lastSettingsTab.current) => {
    lastSettingsTab.current = tab
    setRoute({ page: 'settings', tab })
  }, [])
  const pageViewport = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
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
  const saveBar = useAnimatedPresence<HTMLElement>(dirty)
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
        if (navigation.page !== 'activity' || !navigation.session_id)
          setOpenTask(null)
        if (navigation.page === 'service') {
          navigateToSettings('service')
        } else if (navigation.page === 'dashboard') {
          setRoute({ page: 'dashboard' })
        } else if (navigation.page === 'clis') {
          const value = await refresh()
          if (!isCurrent()) return
          const id = value
            ? detectedCliIds(value.clis, navigationClients.current)[0]
            : firstDetected.current
          setRoute(id ? { page: 'cli', cliId: id } : { page: 'dashboard' })
        } else if (navigation.page === 'activity') {
          setRoute({ page: 'activity' })
          if (navigation.session_id) {
            setOpenTask({
              sessionId: navigation.session_id,
              taskId: navigation.task_id ?? undefined,
              key: ++openTaskKey.current,
            })
          } else if (navigation.task_id) {
            const task = await api.task(navigation.task_id)
            if (!isCurrent()) return
            setOpenTask({
              sessionId: task.session_id,
              taskId: task.id,
              key: ++openTaskKey.current,
            })
          }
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
  }, [navigateToSettings, notify, refresh])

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
  const selectCli = (id: CliId) => {
    invalidateNavigation.current?.()
    setRoute({ page: 'cli', cliId: id })
    if (undetectedIds.includes(id)) setUndetectedOpen(true)
  }
  const accountAuthForCli = (id: CliId) =>
    cliAccountAuth(
      (form ?? snapshot?.settings)?.clis.find((cli) => cli.id === id),
      snapshot?.clis.find(({ config }) => config.id === id),
    )
  const openCliAccount = (id: CliId) => {
    selectCli(id)
    requestAnimationFrame(() => {
      const account = document.getElementById('zcode-account')
      account?.focus({ preventScroll: true })
      account?.scrollIntoView({ block: 'start' })
    })
  }
  const openSettings = (tab?: SettingsTab) => {
    invalidateNavigation.current?.()
    navigateToSettings(tab)
  }
  const editWorkspaces = () => {
    openSettings('tasks')
    requestAnimationFrame(() => {
      const field = document.getElementById('workspaces')
      field?.focus({ preventScroll: true })
      field?.scrollIntoView({ block: 'center' })
    })
  }
  const openActivity = useCallback((task?: TaskTarget) => {
    invalidateNavigation.current?.()
    setRoute({ page: 'activity' })
    setOpenTask(
      task
        ? {
            sessionId: task.session_id,
            taskId: task.id,
            kind: task.kind,
            alert: task.alert,
            key: ++openTaskKey.current,
          }
        : null,
    )
  }, [])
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
        form={form}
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
        onOverview={(id) => {
          invalidateNavigation.current?.()
          if (page === id) return
          setOpenTask(null)
          setRoute({ page: id })
        }}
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
            agents={form?.agents ?? snapshot?.settings.agents ?? []}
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
              onOpenAgents={() => setRoute({ page: 'agents' })}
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
          {saveBar.mounted && (
            <footer
              {...saveBar.props}
              className="flex min-h-14 shrink-0 animate-bar-in flex-wrap items-center justify-between gap-2 border-t border-border bg-surface/95 px-6 py-2 text-xs text-muted-foreground shadow-floating backdrop-blur-md max-compact:px-4"
            >
              {conflict ? (
                <span
                  className="min-w-0 flex-1 basis-52 text-warning"
                  role="alert"
                >
                  {t('settings.newer')}
                </span>
              ) : invalidInactivity ? (
                <span
                  className="min-w-0 flex-1 basis-52 text-danger"
                  role="alert"
                >
                  {t('storage.inactivityOrder')}
                </span>
              ) : saveError ? (
                <span
                  role="alert"
                  className="min-w-0 max-h-20 flex-1 basis-52 overflow-auto wrap-anywhere text-danger select-text"
                >
                  {t('settings.saveFailed', {
                    error: invalidWorkspace
                      ? t('workspaces.invalid')
                      : saveError,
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
                  disabled={
                    disabled || scanDisabled || conflict || invalidInactivity
                  }
                  onClick={() => void save()}
                >
                  {saving && <LoaderCircle className="spin" />}
                  {saving ? t('settings.saving') : t('settings.save')}
                </Button>
              </div>
            </footer>
          )}
        </div>
      </main>
      <UpdateDialog
        dirty={dirty}
        saving={saving}
        onChangelogCloseAutoFocus={() => settingsButton.current?.focus()}
      />
    </div>
  )
}
