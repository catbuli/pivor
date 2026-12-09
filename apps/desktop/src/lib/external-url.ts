export function externalHttpsUrl(value: string): string | null {
  try {
    const url = new URL(value)
    if (
      !value.startsWith('https://') ||
      value.startsWith('https:///') ||
      /[\\\r\n\t]/.test(value) ||
      !url.hostname ||
      url.username ||
      url.password
    )
      return null
    return url.href
  } catch {
    return null
  }
}
