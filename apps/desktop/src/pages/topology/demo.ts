import { useEffect, useLayoutEffect, useState } from 'react'
import type { AgentConfig, TaskRecord, TaskState } from '@/bindings'
import type { MessageKey } from '@/i18n'
import { observePageVisibility, isPageVisible } from '@/lib/page-visibility'
import {
  demoDuration,
  demoEpoch,
  demoTimeAt,
  motionForTask,
  type DemoClock,
} from './motion'
import type { RunObservation } from './use-topology'

type Translate = (key: MessageKey) => string

export const demoApprovalId = 'demo-settings'
export const demoApprovalTaskId = 'demo-b'

type DemoTask = {
  id: string
  caller: string
  agent: keyof typeof demoRoles
  title: MessageKey
  step: MessageKey
  born: number
  started: number
  finished: number
  result: 'succeeded' | 'failed'
  source?: string
  parent?: string
}

const demoRoles = {
  architect: 'topology.demoArchitect',
  worker: 'topology.demoWorker',
  reviewer: 'topology.demoReviewer',
} as const

export function demoAgents(t: Translate): AgentConfig[] {
  return (Object.keys(demoRoles) as (keyof typeof demoRoles)[]).map((id) => ({
    id,
    name: t(demoRoles[id]),
    cli_id: 'codex',
    enabled: true,
    description: null,
    model: null,
    reasoning_effort: null,
    permission: null,
    worktree: null,
    instructions: null,
  }))
}

const script: DemoTask[] = [
  {
    id: 'demo-a',
    caller: 'Antigravity',
    agent: 'architect',
    title: 'topology.demoTests',
    step: 'topology.demoRunning',
    born: 400,
    started: 400,
    finished: 4800,
    result: 'succeeded',
  },
  {
    id: demoApprovalTaskId,
    caller: 'Codex',
    agent: 'worker',
    title: 'topology.demoSnapshot',
    step: 'topology.demoWriting',
    born: 1800,
    started: 3300,
    finished: 17000,
    result: 'succeeded',
  },
  {
    id: 'demo-c',
    caller: 'Codex',
    agent: 'reviewer',
    title: 'topology.demoReview',
    step: 'topology.demoReading',
    born: 5500,
    started: 5500,
    finished: 8900,
    result: 'succeeded',
    source: 'demo-a',
  },
  {
    id: 'demo-resume',
    caller: 'Antigravity',
    agent: 'reviewer',
    title: 'topology.demoContinue',
    step: 'topology.demoReading',
    born: 9300,
    started: 9300,
    finished: 18000,
    result: 'succeeded',
    source: 'demo-a',
    parent: 'demo-c',
  },
  {
    id: 'demo-parallel',
    caller: 'Antigravity',
    agent: 'reviewer',
    title: 'topology.demoReview',
    step: 'topology.demoReading',
    born: 10500,
    started: 10500,
    finished: 19600,
    result: 'succeeded',
  },
  {
    id: 'demo-d',
    caller: 'Antigravity',
    agent: 'architect',
    title: 'topology.demoSummary',
    step: 'topology.demoSummarizing',
    born: 12400,
    started: 12400,
    finished: 15000,
    result: 'failed',
  },
]

const timestamp = (time: number) => new Date(demoEpoch + time).toISOString()

export function demoTimeline(
  time: number,
  approvedAt: number | null,
  t: Translate,
) {
  const records = new Map<string, RunObservation>()
  for (const item of script) {
    if (time < item.born) continue
    const hasApproval = item.id === demoApprovalTaskId
    const approved = Math.max(7600, Math.min(11600, approvedAt ?? 11600))
    const events: [number, TaskState][] = [
      [item.born, item.born < item.started ? 'queued' : 'running'],
    ]
    if (item.started > item.born) events.push([item.started, 'running'])
    if (hasApproval) events.push([7600, 'waiting_input'], [approved, 'running'])
    events.push([item.finished, item.result])
    let entry: RunObservation | undefined
    for (const [at, state] of events) {
      if (time < at) break
      const task: TaskRecord = {
        kind: 'standard',
        id: item.id,
        session_id: item.parent ?? item.id,
        cli_id: 'codex',
        agent_id: item.agent,
        agent_name: t(demoRoles[item.agent]),
        caller: item.caller,
        cwd: '/workspace/pivor',
        prompt: t(item.title),
        state,
        created_at: timestamp(item.born),
        updated_at: timestamp(at),
        started_at: at >= item.started ? timestamp(item.started) : null,
        finished_at: at >= item.finished ? timestamp(item.finished) : null,
        last_activity_at: timestamp(at),
        queue_position: state === 'queued' ? 1 : null,
        model: null,
        reasoning_effort: null,
        parent_task_id: item.parent ?? null,
        handoff: item.source
          ? {
              source_task_id: item.source,
              source_session_id: item.source,
              source_cli_id: 'codex',
              source_agent_id: 'architect',
              source_agent_name: t(demoRoles.architect),
              workspace: 'source',
              include_prompt: false,
              include_output: false,
              include_changes: true,
              history_scope: 'turn',
              include_steps: false,
              include_diff_stats: false,
            }
          : undefined,
        permission: hasApproval ? 'allow_edits' : 'read_only',
        provider_session_id: `native-${item.parent ?? item.id}`,
        output: '',
        error: state === 'failed' ? t('topology.demoFailure') : null,
        exit_code: state === 'failed' ? 1 : state === 'succeeded' ? 0 : null,
        output_truncated: false,
        interactive_approval: hasApproval,
        approvals:
          state === 'waiting_input'
            ? [
                {
                  request_id: demoApprovalId,
                  kind: 'file_change',
                  detail: 'settings.png',
                  expires_at: timestamp(11600),
                  decision: null,
                },
              ]
            : [],
        events:
          at >= item.started
            ? [
                {
                  sequence: 1,
                  kind: 'demo.step',
                  text: '',
                  occurred_at: timestamp(item.started),
                  steps: [
                    {
                      id: item.id,
                      title: t(item.step),
                      state:
                        state === 'succeeded'
                          ? 'completed'
                          : state === 'failed'
                            ? 'failed'
                            : 'running',
                    },
                  ],
                },
              ]
            : [],
      }
      entry = {
        task,
        motion: motionForTask(
          task,
          entry?.task,
          entry?.motion ?? {},
          demoEpoch + at,
          true,
        ),
      }
    }
    if (entry) records.set(item.id, entry)
  }
  return records
}

export function useDemoTopology(enabled: boolean) {
  const [position, setPosition] = useState<{
    clock: DemoClock
    time: number
    scrubbing: boolean
  }>({ clock: { offset: 0 }, time: 0, scrubbing: false })
  const [approvedAt, setApprovedAt] = useState<number | null>(null)
  const { clock, time, scrubbing } = position
  const playing = clock.startedAt !== undefined

  useEffect(
    () =>
      observePageVisibility((visible) => {
        if (visible) return
        const now = performance.now()
        setPosition((current) => {
          const time = demoTimeAt(current.clock, now)
          return { clock: { offset: time }, time, scrubbing: false }
        })
      }),
    [],
  )

  useLayoutEffect(() => {
    if (!enabled || !playing || !isPageVisible()) return
    let frame = 0
    let previous = performance.now()
    function tick(now: number) {
      if (!isPageVisible()) return
      const time = demoTimeAt(clock, now)
      if (time >= demoDuration) {
        setPosition({ clock: { offset: time }, time, scrubbing: false })
        return
      }
      if (now - previous >= 48) {
        previous = now
        setPosition({ clock, time, scrubbing: false })
      }
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [enabled, clock, playing])

  function replay() {
    setApprovedAt(null)
    setPosition({
      clock: { offset: 0, startedAt: performance.now() },
      time: 0,
      scrubbing: false,
    })
  }

  return {
    time,
    playing,
    clock,
    scrubbing,
    approvedAt,
    replay,
    seek: (value: number) => {
      const time = Math.min(demoDuration, Math.max(0, value))
      setPosition((current) => ({ ...current, time, clock: { offset: time } }))
    },
    startScrub: () => {
      const time = demoTimeAt(clock, performance.now())
      setPosition({ clock: { offset: time }, time, scrubbing: true })
    },
    endScrub: () => {
      setPosition((current) =>
        current.scrubbing ? { ...current, scrubbing: false } : current,
      )
    },
    toggle: () => {
      const now = performance.now()
      const time = demoTimeAt(clock, now)
      if (time >= demoDuration) replay()
      else
        setPosition({
          clock: { offset: time, startedAt: playing ? undefined : now },
          time,
          scrubbing: false,
        })
    },
    approve: () => {
      if (time >= 7600 && time < (approvedAt ?? 11600)) setApprovedAt(time)
    },
  }
}
