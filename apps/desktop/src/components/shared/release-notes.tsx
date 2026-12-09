import { lazy, Suspense, type ComponentProps } from 'react'
import { useI18n } from '@/i18n'
import type { ChangelogMarkdown } from '@/components/shared/changelog-markdown'

type Props = ComponentProps<typeof ChangelogMarkdown>

const Markdown = lazy(async () => {
  try {
    const module = await import('./changelog-markdown')
    return { default: module.ChangelogMarkdown }
  } catch {
    return {
      default: ({ content }: Props) => (
        <pre className="whitespace-pre-wrap wrap-anywhere text-xs">
          {content}
        </pre>
      ),
    }
  }
})

export function ReleaseNotes(props: Props) {
  const { t } = useI18n()
  return (
    <Suspense
      fallback={
        <p role="status" className="text-xs text-muted-foreground">
          {t('common.loading')}
        </p>
      }
    >
      <Markdown {...props} />
    </Suspense>
  )
}
