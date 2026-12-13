import { useI18n } from '@/i18n'
import { useCallback, useId, useRef, useState } from 'react'
import { api, errorMessage } from '@/api'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { CopyButton } from '@/components/shared/copy-button'
import { KeyValueList } from '@/components/shared/key-value-list'
import { Section } from '@/components/shared/section'
import { SurfaceCard } from '@/components/shared/surface-card'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { worktreeDetail } from '@/lib/task-labels'
import { useTaskQuery } from '@/lib/use-task-query'

export function TaskWorktreePanel({
  sessionId,
  offline,
  active,
  refreshKey,
  onCleanupSettled,
  onOpenOwner,
}: {
  sessionId: string
  offline: boolean
  active: boolean
  refreshKey: number
  onCleanupSettled: () => void
  onOpenOwner?: () => void
}) {
  const { t } = useI18n()
  const load = useCallback(() => api.sessionWorktree(sessionId), [sessionId])
  const {
    value: status,
    error,
    loading,
    retry,
  } = useTaskQuery(load, refreshKey)
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const [cleaned, setCleaned] = useState(false)
  const [cleanupError, setCleanupError] = useState('')
  const [deleteBranch, setDeleteBranch] = useState(false)
  const [force, setForce] = useState(false)
  const heading = useRef<HTMLHeadingElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const deleteId = useId()
  const forceId = useId()
  const exists = status?.exists && !cleaned
  const blocked = status?.cleanup_blocked
    ? worktreeDetail(status.cleanup_blocked)
    : onOpenOwner
      ? t('worktree.ownerOnly')
      : active
        ? t('worktree.waitForActive')
        : null
  const disabled = offline || loading || !!error || !exists || !!blocked || busy
  const ahead = status?.ahead_commits
  const commits =
    ahead == null
      ? t('worktree.noComparison')
      : ahead > 0
        ? t('worktree.unmergedCommits', { count: ahead })
        : t('worktree.noUnmergedCommits')
  const changes = status?.uncommitted_changes
    ? t('worktree.uncommitted')
    : t('worktree.noUncommitted')
  const deletesBranch = deleteBranch && !!status?.can_delete_branch
  const requiresForce =
    !!status?.uncommitted_changes || (deletesBranch && (ahead ?? 0) > 0)

  const cleanup = async () => {
    if (disabled || (requiresForce && !force)) return
    setBusy(true)
    setCleanupError('')
    try {
      await api.cleanupSessionWorktree(sessionId, {
        delete_branch: deletesBranch,
        force: requiresForce && force,
      })
      setCleaned(true)
      setOpen(false)
    } catch (error) {
      setCleanupError(worktreeDetail(errorMessage(error)))
    } finally {
      retry()
      onCleanupSettled()
      setBusy(false)
    }
  }

  return (
    <Section
      title={t('worktree.title')}
      headingLevel="h3"
      headingRef={heading}
      aria-busy={loading}
    >
      <SurfaceCard className="space-y-3">
        {loading && !status && (
          <p className="wrap-anywhere text-xs text-muted-foreground select-text">
            {t('worktree.loading')}
          </p>
        )}
        {error && (
          <p
            className="wrap-anywhere text-xs text-destructive select-text"
            role="alert"
          >
            {t('worktree.loadFailed', { error })}
            <Button
              type="button"
              variant="link"
              size="xs"
              disabled={loading}
              onClick={retry}
            >
              {t('common.retry')}
            </Button>
          </p>
        )}
        {status && (
          <>
            <KeyValueList
              items={[
                {
                  label: t('worktree.status'),
                  value: exists
                    ? t('worktree.available')
                    : t('worktree.removed'),
                },
                {
                  label: t('worktree.branch'),
                  value: status.branch ?? '—',
                  mono: true,
                },
                {
                  label: t('worktree.mainBranch'),
                  value: status.main_head,
                  mono: true,
                },
                {
                  label: t('worktree.mainPath'),
                  value: status.main_cwd,
                  mono: true,
                },
                { label: t('worktree.comparedWithMain'), value: commits },
                {
                  label: t('worktree.changes'),
                  value: exists ? changes : t('worktree.workspaceRemoved'),
                },
              ]}
            />
            {status.merge_hint && (
              <p className="wrap-anywhere text-xs text-muted-foreground select-text">
                {status.merge_hint}
              </p>
            )}
            {status.merge_command && (
              <div className="space-y-1">
                <p className="wrap-anywhere text-xs text-muted-foreground select-text">
                  {t('worktree.mergeInstruction')}
                </p>
                <div className="flex flex-wrap items-center gap-2">
                  <code className="min-w-0 wrap-anywhere rounded-md bg-muted px-2 py-1 text-xs">
                    {status.merge_command}
                  </code>
                  <CopyButton
                    text={status.merge_command}
                    label={t('worktree.mergeCommand')}
                    variant="text"
                    disabled={!!error || offline || busy}
                  />
                </div>
              </div>
            )}
            {exists && blocked && (
              <p className="wrap-anywhere text-xs text-muted-foreground select-text">
                {blocked}
              </p>
            )}
            {onOpenOwner ? (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={offline}
                onClick={onOpenOwner}
              >
                {t('worktree.openOwner')}
              </Button>
            ) : (
              <Button
                ref={trigger}
                type="button"
                variant="outline"
                size="sm"
                disabled={disabled}
                onClick={() => {
                  setDeleteBranch(false)
                  setForce(false)
                  setCleanupError('')
                  setOpen(true)
                }}
              >
                {t('worktree.remove')}
              </Button>
            )}
            {cleaned && (
              <p className="text-xs text-success" role="status">
                {t('worktree.removalComplete')}
              </p>
            )}
          </>
        )}
      </SurfaceCard>
      <ConfirmDialog
        open={open}
        title={t('worktree.confirmTitle')}
        description={t('worktree.confirmDescription')}
        confirmLabel={
          requiresForce ? t('worktree.force') : t('worktree.remove')
        }
        busyLabel={t('worktree.removing')}
        busy={busy}
        disabled={disabled || (requiresForce && !force)}
        onClose={() => setOpen(false)}
        onConfirm={() => void cleanup()}
        onCloseAutoFocus={() => {
          if (trigger.current && !trigger.current.disabled) {
            trigger.current.focus({ preventScroll: true })
          } else {
            heading.current?.focus()
          }
        }}
      >
        <KeyValueList
          items={[
            {
              label: t('worktree.changes'),
              value: exists ? changes : t('worktree.workspaceRemoved'),
            },
            { label: t('worktree.comparedWithMain'), value: commits },
          ]}
        />
        {status?.can_delete_branch && (
          <div className="flex items-center gap-2">
            <Checkbox
              id={deleteId}
              checked={deleteBranch}
              disabled={busy}
              onCheckedChange={(checked) => {
                setDeleteBranch(checked === true)
                setForce(false)
              }}
            />
            <label htmlFor={deleteId} className="cursor-pointer text-sm">
              {t('worktree.deleteBranch')}
            </label>
          </div>
        )}
        {requiresForce && (
          <div className="flex items-start gap-2">
            <Checkbox
              id={forceId}
              checked={force}
              disabled={busy}
              onCheckedChange={(checked) => setForce(checked === true)}
            />
            <label htmlFor={forceId} className="cursor-pointer text-sm">
              {t('worktree.forceHint')}
            </label>
          </div>
        )}
        {(cleanupError || error || blocked) && (
          <p className="wrap-anywhere text-xs text-destructive" role="alert">
            {cleanupError || error || blocked}
          </p>
        )}
      </ConfirmDialog>
    </Section>
  )
}
