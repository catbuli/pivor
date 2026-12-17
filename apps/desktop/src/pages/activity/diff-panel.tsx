import { useI18n, type MessageKey } from '@/i18n'
import { memo, useCallback, useState } from 'react'
import { ChevronRight, FileDiff, GitBranch, RefreshCw } from 'lucide-react'
import { Collapsible } from 'radix-ui'
import { api } from '@/api'
import { useTaskQuery } from '@/lib/use-task-query'
import { TaskWorktreePanel } from '@/pages/activity/worktree-panel'
import { Button } from '@/ui/components/button'
import { CopyButton } from '@/components/shared/copy-button'
import { EmptyState } from '@/ui/components/empty-state'
import { Section } from '@/components/shared/section'
import { taskTextClass } from './history'
import { cn } from '@/lib/utils'

const statusLabels: Partial<Record<string, MessageKey>> = {
  A: 'diff.added',
  M: 'diff.modified',
  D: 'diff.deleted',
  T: 'diff.typeChanged',
  U: 'diff.unmerged',
  '?': 'diff.untracked',
}

const animatedLineLimit = 400

function diffExceedsAnimatedLineLimit(diff: string) {
  let lineBreak = -1
  for (let line = 0; line < animatedLineLimit; line++) {
    lineBreak = diff.indexOf('\n', lineBreak + 1)
    if (lineBreak < 0 || lineBreak === diff.length - 1) return false
  }
  return true
}

const DiffPreview = memo(function DiffPreview({ diff }: { diff: string }) {
  const { t } = useI18n()
  return (
    <pre
      className={cn(taskTextClass, 'mt-2 rounded-lg bg-background p-3')}
      tabIndex={0}
      aria-label={t('diff.raw')}
    >
      {diff.split(/^([+-].*|@@.*)$/m).map((line, index) => {
        if (
          index % 2 === 0 ||
          line.startsWith('+++ ') ||
          line.startsWith('--- ')
        )
          return line
        return (
          <span
            key={index}
            className={cn(
              line.startsWith('+') && 'bg-success-subtle text-success',
              line.startsWith('-') && 'bg-danger-subtle text-danger',
              line.startsWith('@@') && 'text-info',
            )}
          >
            {line}
          </span>
        )
      })}
    </pre>
  )
})

export function TaskDiffPanel({
  id,
  finished,
  worktreeSessionId,
  onOpenOwner,
  offline,
  sessionActive,
}: {
  id: string
  finished: boolean
  worktreeSessionId: string | null
  onOpenOwner?: () => void
  offline: boolean
  sessionActive: boolean
}) {
  const { t } = useI18n()
  const [worktreeRefreshKey, setWorktreeRefreshKey] = useState(0)
  const [filesOpen, setFilesOpen] = useState(true)
  const [diffOpen, setDiffOpen] = useState(false)
  const load = useCallback(() => api.taskDiff(id), [id])
  const {
    value: summary,
    loading,
    error,
    retry,
  } = useTaskQuery(load, Number(finished), 'manual')
  const totals = summary?.files.reduce(
    (total, file) => ({
      additions: total.additions + file.additions,
      deletions: total.deletions + file.deletions,
    }),
    { additions: 0, deletions: 0 },
  )

  const diffSection = (
    <Section
      title={t(worktreeSessionId ? 'diff.title' : 'diff.workspaceTitle')}
      headingLevel="h3"
      className="border-t border-border pt-4"
      icon={FileDiff}
      aria-busy={loading}
      actions={
        <Button
          type="button"
          size="icon-xs"
          preset="ghost"
          aria-label={t('diff.refresh')}
          title={t('diff.refresh')}
          disabled={loading}
          onClick={() => {
            retry()
            setWorktreeRefreshKey((key) => key + 2)
          }}
        >
          <RefreshCw className={loading ? 'spin' : undefined} />
        </Button>
      }
    >
      <div className="space-y-2.5">
        {error && (
          <p
            className="wrap-anywhere text-xs text-destructive select-text"
            role="alert"
          >
            {t('diff.loadFailed', { error })}
          </p>
        )}
        {summary?.detail && (
          <p className="wrap-anywhere text-xs text-muted-foreground select-text">
            {summary.detail}
          </p>
        )}
        {summary?.available && summary.files.length === 0 && (
          <div className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
            <EmptyState title={t('diff.empty')} className="shrink-0 p-0" />
            {summary.branch && (
              <code className="truncate" title={summary.branch}>
                {summary.branch}
              </code>
            )}
          </div>
        )}
        {!!summary?.files.length && totals && (
          <Collapsible.Root
            open={filesOpen}
            onOpenChange={setFilesOpen}
            className="overflow-hidden rounded-lg border border-border"
          >
            <Collapsible.Trigger className="group flex w-full cursor-pointer items-center gap-2 bg-background px-3 py-2 text-xs tabular-nums transition-interactive hover:bg-rail focus-visible:-outline-offset-2">
              <ChevronRight
                aria-hidden="true"
                className="size-3.5 shrink-0 transition-disclosure group-data-[state=open]:rotate-90"
              />
              <span className="shrink-0 font-medium">
                {t('diff.fileCount', { count: summary.files.length })}
              </span>
              <span className="text-success">+{totals.additions}</span>
              <span className="text-danger">-{totals.deletions}</span>
              {summary.branch && (
                <span
                  className="ml-auto flex min-w-0 items-center gap-1 text-muted-foreground"
                  title={summary.branch}
                >
                  <GitBranch aria-hidden="true" className="size-3 shrink-0" />
                  <code className="truncate">{summary.branch}</code>
                </span>
              )}
            </Collapsible.Trigger>
            <Collapsible.Content
              className={
                summary.files.length <= animatedLineLimit
                  ? 'animate-collapse'
                  : undefined
              }
              inert={!filesOpen}
            >
              <ul
                className="divide-y divide-border px-3"
                aria-label={t('diff.changedFiles')}
              >
                {summary.files.map((file, index) => {
                  const key = statusLabels[file.status]
                  const label = key ? t(key) : file.status
                  return (
                    <li
                      key={`${file.path}:${index}`}
                      className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-baseline gap-x-2 py-2 text-xs"
                    >
                      <span
                        className={cn(
                          'w-4 text-center font-medium text-muted-foreground',
                          file.status === 'A' && 'text-success',
                          file.status === 'D' && 'text-danger',
                        )}
                        title={label}
                      >
                        <span aria-hidden="true">{file.status}</span>
                        <span className="sr-only">{label}</span>
                      </span>
                      <code className="break-all">{file.path}</code>
                      <span className="flex gap-2 whitespace-nowrap tabular-nums">
                        <span className="text-success">+{file.additions}</span>
                        <span className="min-w-7 text-right text-danger">
                          -{file.deletions}
                        </span>
                      </span>
                    </li>
                  )
                })}
              </ul>
            </Collapsible.Content>
          </Collapsible.Root>
        )}
        {summary?.truncated && (
          <p className="wrap-anywhere text-xs text-muted-foreground select-text">
            {t('diff.truncated')}
          </p>
        )}
        {summary?.diff && (
          <Collapsible.Root open={diffOpen} onOpenChange={setDiffOpen}>
            <div className="flex items-center justify-between gap-2">
              <Collapsible.Trigger className="group flex cursor-pointer items-center gap-1.5 rounded-sm py-1 text-sm font-medium">
                <ChevronRight
                  aria-hidden="true"
                  className="size-3.5 transition-disclosure group-data-[state=open]:rotate-90"
                />
                {t('diff.preview')}
              </Collapsible.Trigger>
              <CopyButton
                text={summary.diff}
                label={t('diff.copyLabel')}
                variant="text"
              />
            </div>
            <Collapsible.Content
              className={
                diffExceedsAnimatedLineLimit(summary.diff)
                  ? undefined
                  : 'animate-collapse'
              }
              inert={!diffOpen}
            >
              <DiffPreview diff={summary.diff} />
            </Collapsible.Content>
          </Collapsible.Root>
        )}
      </div>
    </Section>
  )

  return (
    <>
      {diffSection}
      {worktreeSessionId && (
        <TaskWorktreePanel
          sessionId={worktreeSessionId}
          onOpenOwner={onOpenOwner}
          offline={offline}
          active={sessionActive}
          refreshKey={worktreeRefreshKey + Number(sessionActive)}
          onCleanupSettled={retry}
        />
      )}
    </>
  )
}
