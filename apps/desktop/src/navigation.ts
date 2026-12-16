import type { CliId } from '@/bindings'

export type SettingsTab = 'preferences' | 'tasks' | 'service' | 'about'

export type Route =
  | { page: 'dashboard' }
  | { page: 'topology' }
  | { page: 'activity' }
  | { page: 'agents' }
  | { page: 'cli'; cliId: CliId }
  | { page: 'settings'; tab: SettingsTab }
