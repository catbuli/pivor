export function latestRequest<T>(load: () => Promise<T>) {
  let pending: Promise<T> | undefined
  let generation = 0

  return {
    run() {
      if (!pending) {
        generation += 1
        pending = Promise.resolve().then(load)
      }
      const request = pending
      const current = generation
      return {
        request,
        current: () => generation === current,
        finish: () => {
          if (pending === request) pending = undefined
        },
      }
    },
    invalidate() {
      generation += 1
      pending = undefined
    },
  }
}
