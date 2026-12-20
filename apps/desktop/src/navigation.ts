import type { CliId } from '@/bindings'

export type SettingsTab = 'preferences' | 'tasks' | 'service' | 'about'

export type Route =
  | { page: 'dashboard' }
  | { page: 'topology' }
  | { page: 'activity' }
  | { page: 'agents' }
  | { page: 'cli'; cliId: CliId }
  | { page: 'settings'; tab: SettingsTab }

export function routeKey(route: Route) {
  if (route.page === 'cli') return `cli:${route.cliId}`
  if (route.page === 'settings') return `settings:${route.tab}`
  return route.page
}

export function navigationAction(
  current: { route: Route; dirty: boolean; blocked: boolean },
  next: Route,
) {
  if (current.blocked) return 'stay'
  if (current.dirty && routeKey(current.route) !== routeKey(next))
    return 'confirm'
  return 'enter'
}
