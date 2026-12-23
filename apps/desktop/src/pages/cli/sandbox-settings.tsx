import { Collapsible } from 'radix-ui'
import { useState } from 'react'
import type { CliConfig } from '@/bindings'
import { HelpTooltip } from '@/components/shared/help-tooltip'
import { SettingRow } from '@/components/shared/setting-row'
import { useI18n } from '@/i18n'
import {
  antigravityDomainsError,
  approvalMode,
  maxAntigravityDomains,
} from '@/lib/cli-permissions'
import { Field, FieldLabel } from '@/ui/components/field'
import { Switch } from '@/ui/components/switch'
import { Textarea } from '@/ui/components/textarea'

export function SandboxSettings({
  cli,
  disabled,
  onChange,
}: {
  cli: CliConfig
  disabled: boolean
  onChange: (patch: Partial<CliConfig>) => void
}) {
  const { t } = useI18n()
  const codex = cli.id === 'codex'
  const deepseek = cli.id === 'deepseek'
  const readOnly = cli.permission === 'read_only'
  const rootsInactive =
    readOnly || (deepseek && approvalMode(cli) !== 'default')
  const agySandbox = cli.antigravity_sandbox ?? {
    allowed_domains: [],
    writable_roots: [],
  }
  const domainError = antigravityDomainsError(agySandbox.allowed_domains)
  const [editingDomains, setEditingDomains] = useState(false)
  const correctingDomains = !!domainError || editingDomains
  const roots = codex
    ? (cli.codex_sandbox?.writable_roots ?? [])
    : deepseek
      ? (cli.deepseek_sandbox?.writable_roots ?? [])
      : agySandbox.writable_roots
  const rootsId = `${cli.id}-writable-roots`
  const domainsId = 'antigravity-allowed-domains'

  return (
    <>
      {cli.id === 'antigravity' && (!readOnly || correctingDomains) && (
        <div className="inset-divider px-3.5 py-3">
          <Field className="gap-2">
            <FieldLabel htmlFor={domainsId}>
              {t('cli.antigravityDomains')}
            </FieldLabel>
            <p
              id={`${domainsId}-description`}
              className="text-xs text-muted-foreground"
            >
              {t(
                readOnly
                  ? 'cli.antigravityDomainsReadOnly'
                  : cli.interactive_approval
                    ? 'cli.antigravityDomainsManual'
                    : 'cli.antigravityDomainsDescription',
                { max: maxAntigravityDomains },
              )}
            </p>
            <Textarea
              id={domainsId}
              rows={3}
              spellCheck={false}
              autoCapitalize="none"
              disabled={
                disabled ||
                ((readOnly || cli.interactive_approval) && !correctingDomains)
              }
              aria-describedby={
                domainError
                  ? `${domainsId}-description ${domainsId}-error`
                  : `${domainsId}-description`
              }
              aria-invalid={!!domainError}
              value={agySandbox.allowed_domains.join('\n')}
              onFocus={() => setEditingDomains(true)}
              onBlur={() => setEditingDomains(false)}
              onChange={(event) =>
                onChange({
                  antigravity_sandbox: {
                    ...agySandbox,
                    allowed_domains: event.target.value.split('\n'),
                  },
                })
              }
              placeholder="example.com"
              className="resize-y font-mono text-xs leading-relaxed"
            />
            {domainError && (
              <p id={`${domainsId}-error`} className="text-xs text-danger">
                {t(domainError, { max: maxAntigravityDomains })}
              </p>
            )}
          </Field>
        </div>
      )}
      <Collapsible.Root asChild open={deepseek || !readOnly}>
        <Collapsible.Content
          className="animate-collapse"
          inert={readOnly && !deepseek}
        >
          {codex && (
            <SettingRow
              title={t('cli.codexNetworkAccess')}
              htmlFor="codex-network-access"
              className="items-start"
              description={t('cli.codexNetworkDescription')}
              hint={t('cli.codexNetworkHint')}
            >
              {(descriptionId) => (
                <Switch
                  id="codex-network-access"
                  className="mt-0.5"
                  checked={cli.codex_sandbox?.network_access ?? false}
                  disabled={disabled}
                  aria-describedby={descriptionId}
                  onCheckedChange={(network_access) =>
                    onChange({
                      codex_sandbox: { writable_roots: roots, network_access },
                    })
                  }
                />
              )}
            </SettingRow>
          )}
          <div className="inset-divider px-3.5 py-3">
            <Field className="gap-2">
              <div className="inline-flex items-center gap-1.5">
                <FieldLabel htmlFor={rootsId}>
                  {t('cli.codexWritableRoots')}
                </FieldLabel>
                {!deepseek && (
                  <HelpTooltip
                    content={t(
                      codex
                        ? 'cli.codexWritableRootsHint'
                        : 'cli.antigravityWritableRootsHint',
                    )}
                  />
                )}
              </div>
              <p
                id={`${rootsId}-description`}
                className="text-xs text-muted-foreground"
              >
                {t(
                  deepseek
                    ? rootsInactive
                      ? 'cli.deepseekWritableRootsInactive'
                      : 'cli.deepseekWritableRootsDescription'
                    : 'cli.codexWritableRootsDescription',
                )}
              </p>
              <Textarea
                id={rootsId}
                rows={3}
                spellCheck={false}
                disabled={disabled || rootsInactive}
                aria-describedby={`${rootsId}-description`}
                value={roots.join('\n')}
                onChange={(event) => {
                  const writable_roots = event.target.value.split('\n')
                  if (codex) {
                    onChange({
                      codex_sandbox: {
                        network_access:
                          cli.codex_sandbox?.network_access ?? false,
                        writable_roots,
                      },
                    })
                  } else if (deepseek) {
                    onChange({ deepseek_sandbox: { writable_roots } })
                  } else {
                    onChange({
                      antigravity_sandbox: { ...agySandbox, writable_roots },
                    })
                  }
                }}
                placeholder={t('cli.codexWritableRootsPlaceholder')}
                className="resize-y font-mono text-xs leading-relaxed"
              />
            </Field>
          </div>
        </Collapsible.Content>
      </Collapsible.Root>
    </>
  )
}
