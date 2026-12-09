import {
  ArrowUpRight,
  Github,
  MessageSquare,
  Scale,
  UserRound,
} from 'lucide-react'
import { api, errorMessage } from '@/api'
import { ClientUpdates } from '@/components/client-updates'
import { surfaceClass } from '@/components/shared/surface-card'
import { useI18n, type MessageKey } from '@/i18n'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { cn } from '@/lib/utils'

const repositoryUrl = 'https://github.com/catbuli/pivor'
const links = [
  {
    title: 'about.author',
    description: 'CatBuli',
    url: 'https://github.com/catbuli',
    icon: UserRound,
  },
  {
    title: 'about.repository',
    description: 'catbuli / pivor',
    url: repositoryUrl,
    icon: Github,
  },
  {
    title: 'about.feedback',
    descriptionKey: 'about.feedbackHint',
    url: `${repositoryUrl}/issues`,
    icon: MessageSquare,
  },
  {
    title: 'about.license',
    description: 'Apache License 2.0',
    url: `${repositoryUrl}/blob/HEAD/LICENSE`,
    icon: Scale,
  },
] satisfies {
  title: MessageKey
  description?: string
  descriptionKey?: MessageKey
  url: string
  icon: typeof UserRound
}[]

export function AboutSettings() {
  const { t } = useI18n()
  const desktop = useTaskQuery(api.desktopVersion, 0, 'manual')
  const notify = useToast()
  const open = async (url: string) => {
    try {
      await api.openExternalUrl(url)
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
    }
  }

  return (
    <div className="mx-auto max-w-2xl space-y-8 pb-2">
      <div className="flex flex-col items-center pt-5 text-center">
        <img
          src="/favicon.svg"
          alt=""
          width={80}
          height={80}
          className="size-20 shrink-0"
        />
        <h2 className="mt-4 text-xl font-semibold tracking-tight">Pivor</h2>
        <p className="mt-2 max-w-sm text-sm leading-relaxed text-muted-foreground">
          {t('about.description')}
        </p>
        <div className="mt-5 w-full">
          <ClientUpdates
            version={desktop.value ?? import.meta.env.PIVOR_DESKTOP_VERSION}
          />
        </div>
      </div>
      <nav
        aria-label={t('about.links')}
        className="grid grid-cols-2 gap-3 max-rail:grid-cols-1"
      >
        {links.map(
          ({ title, description, descriptionKey, url, icon: Icon }) => (
            <a
              key={title}
              href={url}
              target="_blank"
              rel="noreferrer noopener"
              className={cn(
                surfaceClass,
                'group flex cursor-pointer items-center gap-3 p-4 transition-interactive hover:border-input hover:bg-accent focus-visible:outline-brand',
              )}
              onClick={(event) => {
                event.preventDefault()
                void open(url)
              }}
            >
              <Icon
                className="size-5 shrink-0 text-muted-foreground group-hover:text-foreground"
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <span className="min-w-0 flex-1">
                <span className="block font-medium">{t(title)}</span>
                <span className="block text-xs text-muted-foreground">
                  {descriptionKey ? t(descriptionKey) : description}
                </span>
              </span>
              <ArrowUpRight
                className="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
            </a>
          ),
        )}
      </nav>
      <p className="text-center text-xs text-muted-foreground">
        © 2026 CatBuli and Pivor Contributors
      </p>
    </div>
  )
}
