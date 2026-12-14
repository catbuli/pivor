export function observeDesktopNavigation<T>(
  listen: (onNavigation: () => void) => Promise<() => void>,
  take: () => Promise<T | null>,
  apply: (navigation: T, isCurrent: () => boolean) => Promise<void>,
  onError: (error: unknown) => void,
) {
  let active = true
  let taking = false
  let queued = false
  let revision = 0
  let unlisten: (() => void) | undefined

  const takePending = async () => {
    if (!active) return
    if (taking) {
      queued = true
      return
    }
    taking = true
    do {
      queued = false
      const startedAt = revision
      try {
        const navigation = await take()
        if (!active || revision !== startedAt || !navigation) continue
        const selected = ++revision
        const isCurrent = () => active && revision === selected
        void apply(navigation, isCurrent).catch((error) => {
          if (isCurrent()) onError(error)
        })
      } catch (error) {
        if (active && revision === startedAt) onError(error)
      }
    } while (active && queued)
    taking = false
  }

  const dispose = async (stop: () => void) => {
    try {
      await stop()
    } catch {}
  }
  const subscribe = async () => {
    try {
      const stop = await listen(() => {
        if (unlisten) void takePending()
      })
      if (!active) {
        void dispose(stop)
        return
      }
      unlisten = stop
    } catch (error) {
      if (active) onError(error)
    }
    void takePending()
  }
  void subscribe()

  return {
    invalidate: () => {
      revision += 1
    },
    stop: () => {
      active = false
      if (unlisten) {
        void dispose(unlisten)
        unlisten = undefined
      }
    },
  }
}
