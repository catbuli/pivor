import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { tsImport } from 'tsx/esm/api'
import { formatLocalChangelog } from '../src/lib/changelog.ts'
import { externalHttpsUrl } from '../src/lib/external-url.ts'

const { ChangelogLink, ChangelogMarkdown } = await tsImport(
  '../src/components/shared/changelog-markdown.tsx',
  {
    parentURL: import.meta.url,
    tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
  },
)

const require = createRequire(new URL('../package.json', import.meta.url))
const { createElement } = require('react')
const { renderToStaticMarkup } = require('react-dom/server')

function render(content) {
  return renderToStaticMarkup(
    createElement(ChangelogMarkdown, {
      content,
      onOpenUrl: async () => {},
      onLinkError: (error) => {
        throw error
      },
    }),
  )
}

test('renders CommonMark headings, nested lists, emphasis and literal code with existing styles', () => {
  const html = render(
    '# Changelog\n\n## [0.2.0]\n\n- **Local _updates_**\n  - with `pivor`\n\n3. Download\n4. Install\n\n```md\n## sample\n- literal\n```',
  )
  assert.match(html, /<h2 class="[^"]*text-lg[^"]*">Changelog<\/h2>/)
  assert.match(html, /<h3[^>]*>\[0\.2\.0\]<\/h3>/)
  assert.match(html, /<strong[^>]*>Local <em>updates<\/em><\/strong>/)
  assert.equal((html.match(/<ul/g) ?? []).length, 2)
  assert.match(html, /<code[^>]*>pivor<\/code>/)
  assert.match(html, /<ol start="3"[^>]*>/)
  assert.match(
    html,
    /<pre[^>]*><code[^>]*>## sample\n- literal\n<\/code><\/pre>/,
  )
  assert.match(render('`**literal**`'), />\*\*literal\*\*<\/code>/)
  assert.doesNotMatch(render(''), /<(?:p|h2|ul)>/)
})

test('untrusted notes never render raw HTML, remote images or unsafe links', () => {
  const html = render(
    '<script>alert(1)</script>\n\n<img src="https://evil.test/pixel">\n\n![image](https://evil.test/pixel)\n\n[bad](javascript:alert%281%29) [local](/settings) [email](mailto:test@example.com) [credentials](https://user:pass@example.com) [valid](https://example.com/notes)',
  )
  assert.doesNotMatch(
    html,
    /<script|<img|javascript:|mailto:|user:pass|evil\.test/,
  )
  assert.equal((html.match(/<a /g) ?? []).length, 1)
  assert.match(html, /href="https:\/\/example.com\/notes"/)
  assert.match(html, /rel="noopener noreferrer"/)
  assert.match(
    render('```html\n<script>alert(1)</script>\n```'),
    /&lt;script&gt;alert\(1\)&lt;\/script&gt;/,
  )
})

test('links forward normal, keyboard and middle clicks to the supplied API and surface failures', async () => {
  const opened = []
  const errors = []
  let prevented = 0
  const link = ChangelogLink({
    href: 'https://example.com/notes',
    children: 'Notes',
    onOpenUrl: async (url) => {
      opened.push(url)
    },
    onLinkError: (error) => {
      errors.push(error)
    },
  })
  const event = (button) => ({
    button,
    preventDefault: () => {
      prevented++
    },
  })
  await link.props.onClick(event(0))
  await link.props.onClick(event(0))
  await link.props.onAuxClick(event(1))
  await link.props.onAuxClick(event(2))
  assert.deepEqual(opened, Array(3).fill('https://example.com/notes'))
  assert.equal(prevented, 4)
  assert.deepEqual(errors, [])
  const failure = new Error('Could not open browser')
  const failed = ChangelogLink({
    href: 'https://example.com',
    onOpenUrl: async () => {
      throw failure
    },
    onLinkError: (error) => {
      errors.push(error)
    },
  })
  await failed.props.onClick(event(0))
  assert.deepEqual(errors, [failure])
  const blocked = ChangelogLink({ href: 'javascript:alert(1)' })
  assert.equal(blocked.type, 'span')
  assert.equal(blocked.props.onClick, undefined)
})

test('external links share the application HTTPS and credential policy', () => {
  for (const url of [
    '',
    '/relative',
    '//example.com',
    'http://example.com',
    'mailto:user@example.com',
    'javascript:alert(1)',
    'data:text/html,test',
    'https:///example.com',
    'https://user:pass@example.com',
    'https://user@example.com',
    'https://example.com\\evil',
    'https://example.com\n/path',
    'https://example.com\r/path',
    'https://example.com\t/path',
  ])
    assert.equal(externalHttpsUrl(url), null, url)
  assert.equal(
    externalHttpsUrl('https://example.com/notes?tag=v1#new'),
    'https://example.com/notes?tag=v1#new',
  )
})

test('formatLocalChangelog strips preamble and empty unreleased section while preserving links', () => {
  const sample = [
    '# Changelog',
    '',
    'Release notes for Pivor.',
    '',
    '## [Unreleased]',
    '',
    '## [0.2.0] - 2026-12-17',
    '',
    '- Added feature',
    '',
    '[0.2.0]: https://github.com/catbuli/pivor/releases/tag/v0.2.0',
  ].join('\n')
  const formatted = formatLocalChangelog(sample)
  assert.equal(
    formatted,
    '## [0.2.0] - 2026-12-17\n\n- Added feature\n\n[0.2.0]: https://github.com/catbuli/pivor/releases/tag/v0.2.0',
  )
  assert.match(render(formatted), /href="https:\/\/github\.com\/catbuli\/pivor\/releases\/tag\/v0\.2\.0"/)
  const withUnreleased = '# Changelog\n\n## [Unreleased]\n\n- Draft\n\n## [0.1.0]\n\n- Init'
  assert.equal(formatLocalChangelog(withUnreleased), '## [Unreleased]\n\n- Draft\n\n## [0.1.0]\n\n- Init')
  assert.equal(formatLocalChangelog('Plain notes'), 'Plain notes')
})
