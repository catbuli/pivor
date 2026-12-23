import type { CliConfig, CliId } from '@/bindings'

export function hasApprovalModes(id: CliId) {
  return id === 'codex' || id === 'antigravity' || id === 'deepseek'
}

export function approvalMode(
  cli: Pick<CliConfig, 'interactive_approval' | 'auto_review'>,
) {
  if (cli.interactive_approval) return 'manual'
  return cli.auto_review ? 'auto' : 'default'
}

const trimEntries = (entries: string[] = []) =>
  entries.map((entry) => entry.trim()).filter(Boolean)

function normalizeDomains(entries?: string[]) {
  return [
    ...new Set(
      trimEntries(entries).map((domain) =>
        domain.toLowerCase().replace(/\.$/, ''),
      ),
    ),
  ]
}

const hostnameLabel = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/
export const maxAntigravityDomains = 32

export function antigravityDomainsError(entries?: string[]) {
  const domains = normalizeDomains(entries)
  if (domains.length > maxAntigravityDomains)
    return 'cli.antigravityDomainsLimit' as const
  if (
    domains.some(
      (domain) =>
        domain.length > 253 ||
        /(?:^|\.)(?:[0-9]+|0x[0-9a-f]*)$/.test(domain) ||
        !domain.split('.').every((label) => hostnameLabel.test(label)),
    )
  )
    return 'cli.antigravityDomainsInvalid' as const
}

export function normalizeCliPermissions(cli: CliConfig): CliConfig {
  return {
    ...cli,
    auto_review: hasApprovalModes(cli.id) && approvalMode(cli) === 'auto',
    codex_sandbox: {
      network_access: cli.codex_sandbox?.network_access ?? false,
      writable_roots: trimEntries(cli.codex_sandbox?.writable_roots),
    },
    antigravity_sandbox: {
      allowed_domains: normalizeDomains(
        cli.antigravity_sandbox?.allowed_domains,
      ),
      writable_roots: trimEntries(cli.antigravity_sandbox?.writable_roots),
    },
    deepseek_sandbox: {
      writable_roots: trimEntries(cli.deepseek_sandbox?.writable_roots),
    },
  }
}
