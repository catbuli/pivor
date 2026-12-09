import type { MouseEvent, ReactNode } from 'react'
import Markdown, { type Components } from 'react-markdown'
import { externalHttpsUrl } from '../../lib/external-url'

type LinkActions = {
  onOpenUrl: (url: string) => Promise<void>
  onLinkError: (error: unknown) => void
}

export function ChangelogLink({
  href,
  children,
  onOpenUrl,
  onLinkError,
}: LinkActions & { href?: string; children?: ReactNode }) {
  const url = href ? externalHttpsUrl(href) : null
  if (!url) return <span>{children}</span>
  const open = async (event: MouseEvent<HTMLAnchorElement>) => {
    event.preventDefault()
    if (event.button !== 0 && event.button !== 1) return
    try {
      await onOpenUrl(url)
    } catch (error) {
      onLinkError(error)
    }
  }
  return (
    <a
      href={url}
      target="_blank"
      rel="noopener noreferrer"
      className="text-primary underline underline-offset-4 hover:opacity-80"
      onClick={open}
      onAuxClick={open}
    >
      {children}
    </a>
  )
}

const components: Components = {
  h1: ({ children }) => (
    <h2 className="pt-3 text-lg font-semibold text-foreground first:pt-0">
      {children}
    </h2>
  ),
  h2: ({ children }) => (
    <h3 className="pt-3 text-sm font-semibold text-foreground first:pt-0">
      {children}
    </h3>
  ),
  h3: ({ children }) => (
    <h4 className="pt-3 text-sm font-semibold text-foreground first:pt-0">
      {children}
    </h4>
  ),
  h4: ({ children }) => (
    <h5 className="pt-3 text-sm font-semibold text-foreground first:pt-0">
      {children}
    </h5>
  ),
  h5: ({ children }) => (
    <h6 className="pt-3 text-sm font-semibold text-foreground first:pt-0">
      {children}
    </h6>
  ),
  h6: ({ children }) => (
    <h6 className="pt-3 text-sm font-semibold text-foreground first:pt-0">
      {children}
    </h6>
  ),
  strong: ({ children }) => (
    <strong className="font-semibold text-foreground">{children}</strong>
  ),
  code: ({ children }) => (
    <code className="rounded bg-rail px-1 py-0.5 font-mono text-xs text-foreground">
      {children}
    </code>
  ),
  pre: ({ children }) => (
    <pre className="overflow-x-auto rounded-md bg-rail p-3 font-mono text-xs whitespace-pre-wrap [&>code]:bg-transparent [&>code]:p-0">
      {children}
    </pre>
  ),
  ul: ({ children }) => (
    <ul className="list-disc space-y-1.5 pl-5">{children}</ul>
  ),
  ol: ({ children, start }) => (
    <ol start={start} className="list-decimal space-y-1.5 pl-5">
      {children}
    </ol>
  ),
  blockquote: ({ children }) => (
    <blockquote className="border-l-2 border-border pl-3 text-muted-foreground">
      {children}
    </blockquote>
  ),
  img: ({ alt }) => <span>{alt}</span>,
}

export function ChangelogMarkdown({
  content,
  onOpenUrl,
  onLinkError,
}: LinkActions & { content: string }) {
  return (
    <div className="space-y-3 text-left text-sm leading-relaxed wrap-anywhere text-foreground select-text">
      <Markdown
        skipHtml
        components={{
          ...components,
          a: ({ href, children }) => (
            <ChangelogLink
              href={href}
              onOpenUrl={onOpenUrl}
              onLinkError={onLinkError}
            >
              {children}
            </ChangelogLink>
          ),
        }}
      >
        {content}
      </Markdown>
    </div>
  )
}
