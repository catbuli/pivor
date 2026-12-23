import type { CliCapabilities, CliConfig } from '@/bindings'
import { SettingRow } from '@/components/shared/setting-row'
import { useI18n, type MessageKey } from '@/i18n'
import { approvalMode } from '@/lib/cli-permissions'
import { SegmentedControl } from '@/ui/components/segmented-control'

type ApprovalMode = ReturnType<typeof approvalMode>

export function ApprovalModeSetting({
  cli,
  capabilities,
  disabled,
  onChange,
}: {
  cli: CliConfig
  capabilities?: CliCapabilities
  disabled: boolean
  onChange: (patch: Partial<CliConfig>) => void
}) {
  const { t } = useI18n()
  const readOnly = cli.permission === 'read_only'
  const antigravity = cli.id === 'antigravity'
  const deepseek = cli.id === 'deepseek'
  const manual = !!capabilities?.interactive_approval
  const auto = !!capabilities?.auto_review
  const mode = approvalMode(cli)
  const descriptions: Record<ApprovalMode, MessageKey> = {
    default: deepseek
      ? 'cli.deepseekApprovalDefault'
      : antigravity
        ? 'cli.antigravityApprovalDefault'
        : 'cli.approvalDefaultDescription',
    manual: !manual
      ? 'cli.noApproval'
      : deepseek
        ? 'cli.deepseekApprovalManual'
        : antigravity
          ? readOnly
            ? 'cli.antigravityApprovalReadOnly'
            : 'cli.antigravityApprovalManual'
          : readOnly
            ? 'cli.codexApprovalReadOnly'
            : 'cli.approvalDescription',
    auto: readOnly
      ? 'cli.autoReviewReadOnlyDraft'
      : !auto
        ? 'cli.autoReviewUnavailable'
        : deepseek
          ? 'cli.deepseekAutoReview'
          : 'cli.autoReviewDescription',
  }
  const manualHint = mode === 'manual' && manual && !readOnly
  const hint = deepseek
    ? [
        manualHint && t('cli.approvalHint'),
        manual && t('cli.deepseekApprovalResume'),
      ]
        .filter(Boolean)
        .join(' ')
    : manualHint &&
      (antigravity
        ? t('cli.approvalHint')
        : `${t('cli.approvalHint')} ${t('cli.codexApprovalHint')}`)

  return (
    <SettingRow
      title={t('cli.approvalMode')}
      responsive="wide"
      description={
        <>
          {descriptions[mode] === 'cli.deepseekAutoReview' ? (
            <span className="text-warning">{t(descriptions[mode])}</span>
          ) : (
            t(descriptions[mode])
          )}
          {readOnly && mode !== 'auto' && ` ${t('cli.autoReviewReadOnly')}`}
          {mode === 'auto' &&
            !readOnly &&
            antigravity &&
            ` ${t('cli.antigravityAutoReview')}`}
        </>
      }
      hint={hint}
    >
      {(descriptionId) => (
        <SegmentedControl<ApprovalMode>
          label={t('cli.approvalMode')}
          describedBy={descriptionId}
          disabled={disabled}
          value={mode}
          onChange={(next) =>
            onChange({
              interactive_approval: next === 'manual',
              auto_review: next === 'auto',
            })
          }
          options={[
            { id: 'default', label: t('cli.approvalDefault') },
            { id: 'manual', label: t('cli.manualApproval'), disabled: !manual },
            {
              id: 'auto',
              label: t('cli.autoReview'),
              disabled: readOnly || !auto,
            },
          ]}
        />
      )}
    </SettingRow>
  )
}
