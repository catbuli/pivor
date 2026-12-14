import type { CliId } from '@/bindings'

export type SettingsTab = 'preferences' | 'tasks' | 'service' | 'about'

export type Route =
  | { page: 'dashboard' }
  | { page: 'activity' }
  | { page: 'cli'; cliId: CliId }
  | { page: 'settings'; tab: SettingsTab }
