import { Bot } from 'lucide-react'
import type { NodeState } from './types'

export function PresetIcon() {
  return (
    <Bot
      className="topology-preset-icon"
      size={20}
      strokeWidth={1.5}
      absoluteStrokeWidth
      fill="none"
      aria-hidden="true"
    />
  )
}

const marks = {
  approval: 'M3 1.5v6m3-6v6',
  waiting: 'M3 1.5v6m3-6v6',
  running: 'M3 1.5 7 4.5 3 7.5Z',
  cancelling: 'M2 2h5v5H2Z',
  queued: 'M1.5 4.5h.1m2.9 0h.1m2.9 0h.1',
  verifying: 'M4.5 1a3.5 3.5 0 1 1-3.5 3.5m3.5-2v2l1 1',
  failed: 'm2 2 5 5m0-5L2 7',
  succeeded: 'm1.5 4.5 2 2 4-4',
} satisfies Record<Exclude<NodeState, 'idle'>, string>

export function PresetStatus({ state }: { state: NodeState }) {
  if (state === 'idle') return null
  return (
    <svg
      className="topology-preset-status"
      width={9}
      height={9}
      viewBox="0 0 9 9"
      aria-hidden="true"
    >
      <path
        d={marks[state]}
        fill="none"
        stroke="currentColor"
        strokeWidth={1.35}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}
