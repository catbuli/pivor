import { useI18n } from '@/i18n'
import { useRef, useState, type ReactNode } from 'react'
import { Bot, Pencil, Plus, Trash2, TriangleAlert } from 'lucide-react'
import type {
  AgentConfig,
  CliId,
  CliStatus,
  ContextSummaryConfig,
  Settings,
} from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { CopyButton } from '@/components/shared/copy-button'
import { Section } from '@/components/shared/section'
import { AgentEditor, createEmptyAgent } from '@/pages/agents/agent-editor'
import {
  ContextSummaryEditor,
  supportsContextSummary,
} from '@/pages/agents/context-summary-editor'
import { Button } from '@/ui/components/button'
import { EmptyState } from '@/ui/components/empty-state'
import { StatusBadge } from '@/ui/components/status-badge'
import { SurfaceCard } from '@/ui/components/surface-card'
import { Switch } from '@/ui/components/switch'
import { cliNames } from '@/lib/cli-labels'
import { taskPermission } from '@/lib/task-labels'
import { cn } from '@/lib/utils'

type Editor =
  | { mode: 'create'; agent: AgentConfig }
  | {
      mode: 'edit'
      agent: AgentConfig
      revision: number
      savedAgent?: AgentConfig
    }

const defaultSummary: ContextSummaryConfig = {
  enabled: false,
  cli_id: null,
  model: null,
  reasoning_effort: null,
}

function sameConfig<T extends object>(left?: T, right?: T) {
  if (!left || !right) return left === right
  const keys = Object.keys(left) as (keyof T)[]
  return (
    keys.length === Object.keys(right).length &&
    keys.every((key) => left[key] === right[key])
  )
}

function AgentStateBadge({
  enabled,
  issue,
  unbound = false,
}: {
  enabled: boolean
  issue: string | null
  unbound?: boolean
}) {
  const { t } = useI18n()
  const state = unbound
    ? 'unbound'
    : !enabled
      ? 'disabled'
      : issue
        ? 'warning'
        : 'enabled'
  const labels = {
    enabled: t('agents.stateEnabled'),
    warning: t('agents.stateEnabled'),
    disabled: t('agents.stateDisabled'),
    unbound: t('contextSummary.unbound'),
  }

  return (
    <span className="inline-grid shrink-0">
      {Object.entries(labels).map(([id, label]) => (
        <span
          key={id}
          className="invisible col-start-1 row-start-1 data-[visible=true]:visible"
          data-visible={id === state}
        >
          <StatusBadge
            tone={
              id === 'enabled'
                ? 'success'
                : id === 'warning'
                  ? 'warning'
                  : 'muted'
            }
          >
            {label}
          </StatusBadge>
        </span>
      ))}
    </span>
  )
}

function AgentRow({
  cli,
  name,
  badges,
  description,
  summary,
  issue,
  separated = false,
  children,
}: {
  cli: CliId | null
  name: string
  badges: ReactNode
  description?: string | null
  summary: ReactNode
  issue: string | null
  separated?: boolean
  children: ReactNode
}) {
  return (
    <li
      className={cn(
        'flex flex-wrap items-start justify-between gap-3 px-3.5 py-3.5',
        separated && 'inset-divider',
      )}
    >
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex flex-wrap items-center gap-2">
          {cli ? (
            <CliLogo cli={cli} size="sm" />
          ) : (
            <Bot
              aria-hidden="true"
              className="size-4.5 shrink-0 text-muted-foreground"
            />
          )}
          <span className="truncate font-medium text-foreground">{name}</span>
          {badges}
        </div>
        {description && (
          <p className="text-xs text-muted-foreground">{description}</p>
        )}
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
          {summary}
        </div>
        {issue && (
          <p className="flex items-center gap-1.5 text-xs text-warning">
            <TriangleAlert aria-hidden="true" className="size-3.5 shrink-0" />
            <span>{issue}</span>
          </p>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-2">{children}</div>
    </li>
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
  onChangeContextSummary,
}: {
  settings: Settings
  savedSettings: Settings
  cliStatuses: CliStatus[]
  detectedIds: CliId[]
  disabled: boolean
  onEnvironmentChanged: () => Promise<void>
  onChangeAgents: (updater: (agents: AgentConfig[]) => AgentConfig[]) => void
  onChangeContextSummary: (summary: ContextSummaryConfig) => void
}) {
  const { t } = useI18n()
  const [editor, setEditor] = useState<Editor | null>(null)
  const [summaryInitial, setSummaryInitial] =
    useState<ContextSummaryConfig | null>(null)
  const [deleting, setDeleting] = useState<AgentConfig | null>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const editSummaryButton = useRef<HTMLButtonElement>(null)
  const defaultCli = detectedIds[0] ?? 'codex'
  const summary = settings.context_summary ?? defaultSummary
  const summaryCli = settings.clis.find(({ id }) => id === summary.cli_id)
  const summaryCliStatus = cliStatuses.find(
    ({ config }) => config.id === summary.cli_id,
  )
  const summaryTitle = t('contextSummary.title')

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
      return t('agents.issuePermissionExceeded', {
        cli: cliNames[agent.cli_id],
      })
    const status = cliStatuses.find((item) => item.config.id === agent.cli_id)
    if (status && !status.available && !status.startup_checking)
      return t('agents.issueCliUnavailable', { cli: cliNames[agent.cli_id] })
    return null
  }

  const summaryIssue = () => {
    if (!summary.cli_id) return null
    const cli = cliNames[summary.cli_id]
    if (!supportsContextSummary(summary.cli_id, summaryCliStatus))
      return t('contextSummary.issueUnsupported', { cli })
    if (!summaryCli?.enabled) return t('agents.issueCliDisabled', { cli })
    if (
      summaryCliStatus &&
      !summaryCliStatus.available &&
      !summaryCliStatus.startup_checking
    )
      return t('agents.issueCliUnavailable', { cli })
    return null
  }
  const summaryWarning = summaryIssue()

  const submitAgent = (next: AgentConfig) => {
    if (!editor) return
    if (editor.mode === 'edit') {
      const target = settings.agents.find(({ id }) => id === next.id)
      const savedTarget = savedSettings.agents.find(({ id }) => id === next.id)
      if (
        !target ||
        (editor.savedAgent && !savedTarget) ||
        (savedSettings.revision !== editor.revision &&
          (!sameConfig(target, editor.agent) ||
            !sameConfig(savedTarget, editor.savedAgent)))
      )
        return t('agents.errorConflict')

      onChangeAgents((current) =>
        current.map((item) =>
          item.id === target.id && sameConfig(item, target) ? next : item,
        ),
      )
    } else {
      onChangeAgents((current) => [...current, next])
    }
    setEditor(null)
  }

  const submitSummary = (next: ContextSummaryConfig) => {
    if (!summaryInitial || !sameConfig(summary, summaryInitial))
      return t('contextSummary.errorConflict')
    onChangeContextSummary(next)
    setSummaryInitial(null)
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
            <ul>
              {settings.agents.map((agent, index) => {
                const issue = issueForAgent(agent)
                return (
                  <AgentRow
                    key={agent.id}
                    cli={agent.cli_id}
                    name={agent.name}
                    separated={index > 0}
                    badges={
                      <AgentStateBadge enabled={agent.enabled} issue={issue} />
                    }
                    description={agent.description}
                    summary={
                      <>
                        <span>{summaryParts(agent).join(' · ')}</span>
                        <span className="inline-flex items-center gap-1 font-mono opacity-80">
                          {agent.id}
                          <CopyButton text={agent.id} label={t('agents.id')} />
                        </span>
                      </>
                    }
                    issue={issue}
                  >
                    <Switch
                      aria-label={t('agents.toggleAgent', {
                        name: agent.name,
                      })}
                      checked={agent.enabled}
                      disabled={disabled}
                      onCheckedChange={(enabled) =>
                        onChangeAgents((current) =>
                          current.map((item) =>
                            item.id === agent.id ? { ...item, enabled } : item,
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
                  </AgentRow>
                )
              })}
            </ul>
          </SurfaceCard>
        )}
      </Section>

      <Section
        title={t('contextSummary.sectionTitle')}
        icon={Bot}
        hint={t('contextSummary.hint')}
      >
        <SurfaceCard padding="none">
          <ul>
            <AgentRow
              cli={summary.cli_id}
              name={summaryTitle}
              badges={
                <>
                  <StatusBadge tone="muted">
                    {t('contextSummary.builtIn')}
                  </StatusBadge>
                  <AgentStateBadge
                    enabled={summary.enabled}
                    issue={summaryWarning}
                    unbound={!summary.cli_id}
                  />
                </>
              }
              description={t('contextSummary.description')}
              summary={
                <span>
                  {summary.cli_id
                    ? [
                        cliNames[summary.cli_id],
                        summary.model,
                        summary.reasoning_effort,
                        t('cli.readOnly'),
                      ]
                        .filter(Boolean)
                        .join(' · ')
                    : t('contextSummary.unbound')}
                </span>
              }
              issue={summaryWarning}
            >
              <Switch
                aria-label={t('agents.toggleAgent', { name: summaryTitle })}
                checked={summary.enabled}
                disabled={
                  disabled ||
                  !summaryCli ||
                  !supportsContextSummary(summaryCli.id, summaryCliStatus)
                }
                onCheckedChange={(enabled) =>
                  onChangeContextSummary({ ...summary, enabled })
                }
              />
              <Button
                ref={editSummaryButton}
                type="button"
                size="icon-sm"
                preset="ghost"
                disabled={disabled}
                aria-label={t('contextSummary.editTitle')}
                title={t('contextSummary.editTitle')}
                onClick={() => setSummaryInitial(summary)}
              >
                <Pencil className="size-3.5" />
              </Button>
            </AgentRow>
          </ul>
        </SurfaceCard>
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

      {summaryInitial && (
        <ContextSummaryEditor
          initial={summaryInitial}
          clis={settings.clis}
          cliStatuses={cliStatuses}
          disabled={disabled}
          onEnvironmentChanged={onEnvironmentChanged}
          onClose={() => setSummaryInitial(null)}
          onCloseAutoFocus={() => editSummaryButton.current?.focus()}
          onSubmit={submitSummary}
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
