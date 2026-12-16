import { useI18n } from '@/i18n'
import { useRef, useState } from 'react'
import { Bot, Pencil, Plus, Trash2, TriangleAlert } from 'lucide-react'
import type { AgentConfig, CliId, CliStatus, Settings } from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { CopyButton } from '@/components/shared/copy-button'
import { Section } from '@/components/shared/section'
import {
  AgentEditor,
  createEmptyAgent,
} from '@/pages/agents/agent-editor'
import { Button } from '@/ui/components/button'
import { EmptyState } from '@/ui/components/empty-state'
import { StatusBadge } from '@/ui/components/status-badge'
import { SurfaceCard } from '@/ui/components/surface-card'
import { Switch } from '@/ui/components/switch'
import { cliNames } from '@/lib/cli-labels'
import { taskPermission } from '@/lib/task-labels'

type Editor =
  | { mode: 'create'; agent: AgentConfig }
  | {
      mode: 'edit'
      agent: AgentConfig
      revision: number
      savedAgent?: AgentConfig
    }

function sameAgent(left?: AgentConfig, right?: AgentConfig) {
  if (!left || !right) return left === right
  const keys = Object.keys(left) as (keyof AgentConfig)[]
  return (
    keys.length === Object.keys(right).length &&
    keys.every((key) => left[key] === right[key])
  )
}

export function AgentsPage({
  settings,
  savedSettings,
  cliStatuses,
  detectedIds,
  disabled,
  onEnvironmentChanged,
  onChangeAgents,
}: {
  settings: Settings
  savedSettings: Settings
  cliStatuses: CliStatus[]
  detectedIds: CliId[]
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onChangeAgents: (updater: (agents: AgentConfig[]) => AgentConfig[]) => void
}) {
  const { t } = useI18n()
  const [editor, setEditor] = useState<Editor | null>(null)
  const [deleting, setDeleting] = useState<AgentConfig | null>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const defaultCli = detectedIds[0] ?? 'codex'

  const openCreate = () => {
    setEditor({
      mode: 'create',
      agent: createEmptyAgent(defaultCli),
    })
  }

  const openEdit = (agent: AgentConfig) => {
    setEditor({
      mode: 'edit',
      agent: { ...agent },
      revision: savedSettings.revision,
      savedAgent: savedSettings.agents.find(({ id }) => id === agent.id),
    })
  }

  const summaryParts = (agent: AgentConfig) => {
    const parts: string[] = [cliNames[agent.cli_id]]
    if (agent.model) parts.push(agent.model)
    if (agent.reasoning_effort) parts.push(agent.reasoning_effort)
    if (agent.permission) parts.push(taskPermission(agent.permission))
    if (agent.worktree === true) parts.push(t('agents.worktreeAlways'))
    if (agent.worktree === false) parts.push(t('agents.worktreeNever'))
    if (agent.instructions?.trim()) parts.push(t('agents.hasInstructions'))
    return parts
  }

  const issueForAgent = (agent: AgentConfig) => {
    const bound = settings.clis.find((cli) => cli.id === agent.cli_id)
    if (!bound?.enabled)
      return t('agents.issueCliDisabled', { cli: cliNames[agent.cli_id] })
    if (agent.permission === 'allow_edits' && bound.permission === 'read_only')
      return t('agents.issuePermissionExceeded', { cli: cliNames[agent.cli_id] })
    const status = cliStatuses.find((item) => item.config.id === agent.cli_id)
    if (status && !status.available && !status.startup_checking)
      return t('agents.issueCliUnavailable', { cli: cliNames[agent.cli_id] })
    return null
  }

  const submitAgent = (next: AgentConfig) => {
    if (!editor) return
    if (editor.mode === 'edit') {
      const target = settings.agents.find(({ id }) => id === next.id)
      const savedTarget = savedSettings.agents.find(({ id }) => id === next.id)
      if (
        !target ||
        (editor.savedAgent && !savedTarget) ||
        (savedSettings.revision !== editor.revision &&
          (!sameAgent(target, editor.agent) ||
            !sameAgent(savedTarget, editor.savedAgent)))
      )
        return t('agents.errorConflict')

      onChangeAgents((current) =>
        current.map((item) =>
          item.id === target.id && sameAgent(item, target) ? next : item,
        ),
      )
    } else {
      onChangeAgents((current) => [...current, next])
    }
    setEditor(null)
  }

  const confirmDelete = () => {
    if (!deleting) return
    const targetId = deleting.id
    onChangeAgents((current) => current.filter((item) => item.id !== targetId))
    setDeleting(null)
  }

  return (
    <div className="space-y-6">
      <Section
        title={t('agents.sectionTitle')}
        icon={Bot}
        actions={
          settings.agents.length > 0 ? (
            <Button
              ref={addButton}
              type="button"
              size="sm"
              disabled={disabled || settings.agents.length >= 64}
              onClick={openCreate}
            >
              <Plus strokeWidth={1.75} />
              {t('agents.new')}
            </Button>
          ) : undefined
        }
      >
        {settings.agents.length > 0 && (
          <p className="mb-3 text-xs text-muted-foreground">
            {t('agents.sectionDescription')}
          </p>
        )}
        {!settings.agents.length ? (
          <EmptyState
            preset="panel"
            icon={<Bot className="size-6" />}
            title={t('agents.emptyTitle')}
            description={t('agents.emptyDescription')}
            action={
              <Button
                ref={addButton}
                type="button"
                size="sm"
                disabled={disabled}
                onClick={openCreate}
              >
                <Plus strokeWidth={1.75} />
                {t('agents.new')}
              </Button>
            }
          />
        ) : (
          <SurfaceCard padding="none">
            <ul className="divide-y divide-border">
              {settings.agents.map((agent) => {
                const issue = issueForAgent(agent)
                return (
                  <li
                    key={agent.id}
                    className="flex flex-wrap items-start justify-between gap-3 px-4 py-3.5"
                  >
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <CliLogo cli={agent.cli_id} size="sm" />
                        <span className="truncate font-medium text-foreground">
                          {agent.name}
                        </span>
                        <StatusBadge
                          tone={
                            !agent.enabled
                              ? 'muted'
                              : issue
                                ? 'warning'
                                : 'success'
                          }
                        >
                          {agent.enabled
                            ? t('agents.stateEnabled')
                            : t('agents.stateDisabled')}
                        </StatusBadge>
                      </div>
                      {agent.description && (
                        <p className="text-xs text-muted-foreground">
                          {agent.description}
                        </p>
                      )}
                      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                        <span>{summaryParts(agent).join(' · ')}</span>
                        <span className="inline-flex items-center gap-1 font-mono text-[11px] opacity-80">
                          {agent.id}
                          <CopyButton text={agent.id} label={t('agents.id')} />
                        </span>
                      </div>
                      {issue && (
                        <p className="flex items-center gap-1.5 text-xs text-warning">
                          <TriangleAlert
                            aria-hidden="true"
                            className="size-3.5 shrink-0"
                          />
                          <span>{issue}</span>
                        </p>
                      )}
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Switch
                        aria-label={t('agents.toggleAgent', {
                          name: agent.name,
                        })}
                        checked={agent.enabled}
                        disabled={disabled}
                        onCheckedChange={(enabled) =>
                          onChangeAgents((current) =>
                            current.map((item) =>
                              item.id === agent.id
                                ? { ...item, enabled }
                                : item,
                            ),
                          )
                        }
                      />
                      <Button
                        type="button"
                        size="icon-sm"
                        preset="ghost"
                        disabled={disabled}
                        aria-label={t('agents.edit')}
                        title={t('agents.edit')}
                        onClick={() => openEdit(agent)}
                      >
                        <Pencil className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        size="icon-sm"
                        preset="ghost"
                        disabled={disabled}
                        aria-label={t('agents.delete')}
                        title={t('agents.delete')}
                        onClick={() => setDeleting(agent)}
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    </div>
                  </li>
                )
              })}
            </ul>
          </SurfaceCard>
        )}
      </Section>

      {editor && (
        <AgentEditor
          key={editor.agent.id}
          open
          mode={editor.mode}
          initial={editor.agent}
          existingAgents={settings.agents}
          clis={settings.clis}
          cliStatuses={cliStatuses}
          defaultWorktree={settings.default_worktree}
          disabled={disabled}
          onEnvironmentChanged={onEnvironmentChanged}
          onClose={() => setEditor(null)}
          onSubmit={submitAgent}
        />
      )}

      <ConfirmDialog
        open={!!deleting}
        title={t('agents.deleteTitle')}
        description={t('agents.deleteDescription', {
          name: deleting?.name ?? '',
        })}
        confirmLabel={t('agents.delete')}
        onClose={() => setDeleting(null)}
        onConfirm={confirmDelete}
        onCloseAutoFocus={() => addButton.current?.focus()}
      />
    </div>
  )
}
