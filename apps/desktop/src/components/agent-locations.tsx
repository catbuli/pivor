import { useRef } from 'react'
import { Dialog } from 'radix-ui'
import type { LocationSource, McpClientStatus, McpLocations } from '@/bindings'
import { useI18n } from '@/i18n'
import { cliNames } from '@/lib/cli-labels'
import { mcpItemLabel } from '@/lib/mcp-labels'
import { CopyButton } from '@/components/shared/copy-button'
import { ContentDialog } from '@/components/shared/content-dialog'
import { Button } from '@/components/ui/button'

function Location({
  label,
  path,
  source,
}: {
  label: string
  path: string | null
  source?: LocationSource
}) {
  const { t } = useI18n()
  return (
    <div className="min-w-0 text-xs">
      <div className="flex flex-wrap items-center gap-x-2">
        <span className="font-medium">{label}</span>
        {source && (
          <span className="text-muted-foreground">
            {t(`locations.${source}`)}
          </span>
        )}
      </div>
      {path && (
        <div className="flex min-w-0 items-start gap-1">
          <code className="min-w-0 pt-1 whitespace-pre-wrap wrap-anywhere select-text">
            {path}
          </code>
          <CopyButton label={label} text={path} />
        </div>
      )}
    </div>
  )
}

export function ExecutionLocation({ locations }: { locations: McpLocations }) {
  const { t } = useI18n()
  if (locations.target_source === 'isolated' && !locations.execution_root)
    return null
  return (
    <Location
      label={t('locations.execution')}
      path={locations.execution_root}
      source={locations.execution_source}
    />
  )
}

export function ReviewTarget({
  client,
  onConfirm,
}: {
  client: McpClientStatus
  onConfirm: () => void
}) {
  const { t } = useI18n()
  const cancel = useRef<HTMLButtonElement>(null)
  const locations = client.locations
  if (!locations?.review_reason) return null
  return (
    <ContentDialog
      title={t('locations.title', { agent: cliNames[client.id] })}
      description={t(`locations.${locations.review_reason}`)}
      onOpenAutoFocus={(event) => {
        event.preventDefault()
        cancel.current?.focus()
      }}
    >
      <div className="min-h-0 space-y-4 overflow-y-auto border-y border-border p-5">
        <ExecutionLocation locations={locations} />
        <Location
          label={t('mcp.configPath')}
          path={client.config_path}
          source={locations.target_source}
        />
        {client.items.map(
          (item) =>
            item.path &&
            item.id !== 'mcp_config' && (
              <Location
                key={item.id}
                label={mcpItemLabel(client.id, item)}
                path={item.path}
              />
            ),
        )}
        {(client.state === 'conflict' ||
          client.state === 'different_command') && (
          <p className="text-xs text-warning">{t('mcp.replaceHint')}</p>
        )}
        <p className="text-xs text-muted-foreground">{t('locations.hint')}</p>
      </div>
      <div className="flex shrink-0 flex-wrap justify-end gap-2 px-5 py-3.5">
        <Dialog.Close asChild>
          <Button ref={cancel} type="button" size="sm" variant="outline">
            {t('common.cancel')}
          </Button>
        </Dialog.Close>
        <Button type="button" size="sm" onClick={onConfirm}>
          {t('locations.confirm')}
        </Button>
      </div>
    </ContentDialog>
  )
}
