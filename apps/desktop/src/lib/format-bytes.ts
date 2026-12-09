import { getLocale } from '@/i18n'

export function formatBytes(value: number) {
  const locale = getLocale()
  if (value < 1024) return `${value.toLocaleString(locale)} B`
  const units = ['KiB', 'MiB', 'GiB', 'TiB']
  let amount = value / 1024
  let index = 0
  while (amount >= 1024 && index < units.length - 1) {
    amount /= 1024
    index += 1
  }
  return `${amount.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 })} ${units[index]}`
}
