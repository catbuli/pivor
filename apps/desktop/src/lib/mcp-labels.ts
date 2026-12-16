import type { CliId, McpCheckItem } from '@/bindings'
import { getLocale, translate, type MessageKey } from '@/i18n/locale'
import en from '@/i18n/locales/en.json' with { type: 'json' }

const fileLabels: Record<string, MessageKey> = {
  plugin_skill: 'mcp.skill',
  plugin_manifest: 'mcp.manifest',
  obsolete_plugin_files: 'mcp.obsolete',
  legacy_global_dedup: 'mcp.legacy',
}

export function mcpItemLabel(id: CliId, item: McpCheckItem) {
  if (item.id === 'mcp_config')
    return translate(id === 'deepseek' ? 'mcp.pluginConfig' : 'mcp.config')
  return Object.hasOwn(fileLabels, item.id)
    ? translate(fileLabels[item.id])
    : item.label
}

const descriptions = new Map(
  (Object.keys(en) as MessageKey[])
    .filter((key) => key.startsWith('mcp.detail.'))
    .map((key) => [en[key], key]),
)

const checks = (
  [
    'mcp.invalidDirectory',
    'mcp.probeSuccess',
    'mcp.agentProbeSuccess',
    'mcp.bridgeError',
    'mcp.initError',
    'mcp.discoveryError',
    'mcp.queryError',
    'mcp.agentQueryError',
  ] as const
).map((key) => {
  const [prefix, param, suffix] = en[key].split(/\{\{(\w+)\}\}/)
  return { key, prefix, param, suffix }
})

function checkDetail(detail: string) {
  const key = descriptions.get(detail)
  if (key) return translate(key)
  for (const { key, prefix, param, suffix } of checks) {
    if (detail.startsWith(prefix) && detail.endsWith(suffix))
      return translate(key, {
        [param]: detail.slice(prefix.length, detail.length - suffix.length),
      })
  }
  return detail
}

const webProfile = en['mcp.webProfile'].split('{{detail}}')[0]
const sharedFile = '. ' + en['mcp.sharedFile'].split('{{path}}')[0]
const sharedSuffix = en['mcp.sharedFile'].split('{{path}}')[1]

export function mcpDetail(detail: string) {
  if (getLocale() === 'en') return detail
  if (detail.startsWith(webProfile))
    return translate('mcp.webProfile', {
      detail: checkDetail(detail.slice(webProfile.length)),
    })
  const index = detail.indexOf(sharedFile)
  if (index !== -1 && detail.endsWith(sharedSuffix)) {
    const path = detail.slice(index + sharedFile.length, -sharedSuffix.length)
    return (
      checkDetail(detail.slice(0, index)) +
      translate('mcp.sharedFile', { path })
    )
  }
  return checkDetail(detail)
}
