export function formatLocalChangelog(content: string): string {
  const lines = content.replace(/\r\n/g, '\n').split('\n')
  let start = -1
  let fence = ''
  for (let index = 0; index < lines.length; index++) {
    const trimmed = lines[index].trimStart()
    const marker = trimmed.match(/^(`{3,}|~{3,})/)?.[1]
    if (marker) {
      fence = !fence
        ? marker
        : trimmed.startsWith(fence[0].repeat(fence.length))
          ? ''
          : fence
      continue
    }
    if (!fence && /^##\s+/.test(lines[index])) {
      start = index
      break
    }
  }
  if (start === -1) return content
  return lines
    .slice(start)
    .join('\n')
    .replace(/^##\s+\[?Unreleased\]?\s*\n+(?=##\s+|$)/i, '')
}
