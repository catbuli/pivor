import { List, Pause, Play, RotateCcw } from 'lucide-react'
import type { CSSProperties } from 'react'
import { PageHeader } from '@/components/shared/page-header'
import { useI18n } from '@/i18n'
import { Button } from '@/ui/components/button'
import type { useDemoTopology } from './demo'
import type { taskCounts } from './model'
import { demoDuration, formatTopologyTime } from './motion'
import type { TaskFilter } from './types'

export function TopologyHud({
  counts,
  stale,
  demo,
  demoAvailable,
  realWaiting,
  filter,
  onFilter,
  onDemoChange,
  onReset,
}: {
  counts: ReturnType<typeof taskCounts> | null
  stale: boolean
  demo: boolean
  demoAvailable: boolean
  realWaiting: number
  filter?: TaskFilter
  onFilter: (filter: TaskFilter) => void
  onDemoChange: (checked: boolean) => void
  onReset: () => void
}) {
  const { t } = useI18n()
  return (
    <PageHeader
      className="topology-hud"
      title={t('nav.topology')}
      actions={
        <div className="topology-actions">
          {demo && realWaiting > 0 && (
            <button
              type="button"
              className="topology-return-live"
              onClick={() => onDemoChange(false)}
            >
              {t('topology.realWaiting', { count: realWaiting })}
            </button>
          )}
          {demoAvailable && (
            <Button
              size="sm"
              preset={demo ? 'secondary' : 'ghost'}
              aria-pressed={demo}
              onClick={() => onDemoChange(!demo)}
            >
              <Play strokeWidth={1.75} />
              {t(demo ? 'topology.returnLive' : 'topology.demo')}
            </Button>
          )}
          <Button
            size="sm"
            preset="ghost"
            className="topology-reset"
            onClick={onReset}
            aria-label={t('topology.resetCamera')}
            title={t('topology.resetCamera')}
          >
            <RotateCcw strokeWidth={1.75} />
            <span>{t('topology.reset')}</span>
          </Button>
        </div>
      }
    >
      <div
        className="topology-metrics"
        aria-label={t(demo ? 'topology.demoLayer' : 'topology.liveCounts')}
        data-stale={stale}
      >
        {(['running', 'queued', 'waiting', 'all'] as const).map((state) => {
          const approval =
            state === 'waiting' &&
            !!counts?.waiting &&
            counts.approvals === counts.waiting
          return (
            <button
              type="button"
              className="topology-metric"
              key={state}
              data-state={state}
              aria-pressed={filter === state}
              onClick={() => onFilter(state)}
            >
              {state === 'all' ? (
                <List size={13} />
              ) : (
                <span className="topology-dot" />
              )}
              <span>
                {t(
                  approval
                    ? 'topology.approvalPending'
                    : `topology.filter.${state}`,
                )}
              </span>
              <strong>{counts?.[state] ?? '—'}</strong>
            </button>
          )
        })}
      </div>
    </PageHeader>
  )
}

export function DemoPlayback({
  playback,
}: {
  playback: ReturnType<typeof useDemoTopology>
}) {
  const { t } = useI18n()
  const { time, playing, toggle, seek, replay, startScrub, endScrub } = playback
  const action = t(playing ? 'topology.pause' : 'topology.play')
  const timeLabel = `${formatTopologyTime(time)} / ${formatTopologyTime(demoDuration)}`
  return (
    <div
      className="topology-playback"
      role="group"
      aria-label={t('topology.demoLayer')}
    >
      <Button
        size="icon-xs"
        preset="ghost"
        onClick={time >= demoDuration ? replay : toggle}
        aria-label={action}
        title={action}
      >
        {playing ? <Pause /> : <Play />}
      </Button>
      <input
        type="range"
        min={0}
        max={demoDuration}
        step={1}
        value={Math.floor(time)}
        style={
          {
            '--seek-progress': `${(100 * time) / demoDuration}%`,
          } as CSSProperties
        }
        aria-label={t('topology.progress')}
        aria-valuetext={timeLabel}
        onPointerDown={(event) => {
          if (!event.isPrimary || event.button !== 0) return
          event.currentTarget.setPointerCapture(event.pointerId)
          startScrub()
        }}
        onLostPointerCapture={endScrub}
        onPointerCancel={endScrub}
        onBlur={endScrub}
        onChange={(event) => seek(event.currentTarget.valueAsNumber)}
      />
      <span>{timeLabel}</span>
      <Button size="xs" preset="ghost" onClick={replay}>
        <RotateCcw />
        {t('topology.replay')}
      </Button>
    </div>
  )
}
