import { useEffect, useRef, useState } from 'react'

export function useAnimatedPresence<T extends HTMLElement = HTMLDivElement>(
  present: boolean,
  onExited?: () => void,
) {
  const ref = useRef<T>(null)
  const exited = useRef(onExited)
  exited.current = onExited
  const [retained, setRetained] = useState(present)

  useEffect(() => {
    if (present) {
      setRetained(true)
      return
    }
    let active = true
    const animations = ref.current?.getAnimations() ?? []
    void Promise.allSettled(
      animations.map((animation) => animation.finished),
    ).then(() => {
      if (!active) return
      setRetained(false)
      exited.current?.()
    })
    return () => {
      active = false
    }
  }, [present])

  return {
    mounted: present || retained,
    props: {
      ref,
      'data-state': present ? ('open' as const) : ('closed' as const),
      inert: !present,
    },
  }
}
