import { readFileSync, rmSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { toString } from 'mdast-util-to-string'
import remarkParse from 'remark-parse'
import { unified } from 'unified'
import { projectRoot } from './paths.mjs'
import { normalizeVersion } from './release-version.mjs'

export function extractChangelog(content, version) {
  const normalized = normalizeVersion(version)
  const markdown = content.replace(/\r\n/g, '\n')
  const tree = unified().use(remarkParse).parse(markdown)
  const headings = tree.children.filter(
    (node) => node.type === 'heading' && node.depth === 2,
  )
  const literal = RegExp.escape(normalized)
  const heading = new RegExp(
    `^(?:\\[v?${literal}\\]|v?${literal})(?:\\s+-\\s+.*)?\\s*$`,
  )
  const index = headings.findIndex((node) => heading.test(toString(node)))
  if (index === -1) return null
  const text = markdown
    .slice(
      headings[index].position.end.offset,
      headings[index + 1]?.position.start.offset,
    )
    .trim()
  return text.length > 0 ? text : null
}

function runCli() {
  const { values } = parseArgs({
    options: {
      version: { type: 'string' },
      changelog: { type: 'string' },
      output: { type: 'string' },
      optional: { type: 'boolean' },
    },
  })
  if (!values.version?.trim()) {
    throw new Error('Missing required option --version')
  }
  const changelogPath = values.changelog
    ? resolve(values.changelog)
    : resolve(projectRoot, 'CHANGELOG.md')
  const content = readFileSync(changelogPath, 'utf8')
  const notes = extractChangelog(content, values.version.trim())
  if (!notes) {
    if (values.optional) {
      if (values.output) rmSync(resolve(values.output), { force: true })
      return
    }
    throw new Error(
      `Version ${values.version.trim()} was not found in ${changelogPath}`,
    )
  }
  if (values.output) {
    writeFileSync(resolve(values.output), `${notes}\n`)
  } else {
    process.stdout.write(`${notes}\n`)
  }
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    runCli()
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  }
}
