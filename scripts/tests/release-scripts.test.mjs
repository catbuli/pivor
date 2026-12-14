import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { extractChangelog } from '../extract-changelog.mjs'
import { buildReleaseManifest } from '../generate-release-manifest.mjs'

const root = resolve(import.meta.dirname, '../..')
const changelog =
  '# Changelog\r\n\r\n## [Unreleased]\r\n\r\n## [1.2.0] - 2026-12-09\r\n\r\n### Added\r\n\r\n- **Local** updates with `pivor`\r\n\r\n```md\r\n## Example heading\r\n```\r\n\r\n## [1.1.0]\r\n\r\n- Older\r\n'

function temporary(t) {
  const directory = mkdtempSync(join(tmpdir(), 'pivor-release-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  return directory
}

function put(directory, name, content) {
  const path = join(directory, name)
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, content)
  return path
}

function cli(script, args) {
  return spawnSync(process.execPath, [join(root, 'scripts', script), ...args], {
    cwd: root,
    encoding: 'utf8',
  })
}

test('extract-changelog supports exact versions, Markdown fences, CRLF and module imports', () => {
  assert.equal(
    extractChangelog(changelog, 'v1.2.0'),
    '### Added\n\n- **Local** updates with `pivor`\n\n```md\n## Example heading\n```',
  )
  assert.equal(extractChangelog(changelog, '1.1.0'), '- Older')
  assert.equal(extractChangelog(changelog, '1.2.1'), null)
  assert.equal(
    extractChangelog(
      '## v1.2.0-beta.1+test - date\n\nNotes',
      '1.2.0-beta.1+test',
    ),
    'Notes',
  )
  assert.equal(extractChangelog('## [1.2.0]\n\n## [1.1.0]\nOld', '1.2.0'), null)
  assert.throws(() => extractChangelog(changelog, '1.02.0'), /Invalid SemVer/)
})

test('changelog extraction follows Markdown block boundaries rather than heading-like text', () => {
  const source =
    '## [1.2.0]\n\n> ## quoted heading\n\n    ## indented code\n\n~~~md\n## fenced heading\n~~~\n\n- Item\n\n  ## nested heading\n\nNext release\n------------\n\nOlder'
  assert.equal(
    extractChangelog(source, '1.2.0'),
    source.slice(source.indexOf('>'), source.indexOf('Next release')).trim(),
  )
  assert.equal(
    extractChangelog(
      'v1.2.0\n------\n\nSetext notes\n\n## [1.1.0]\n\nOlder',
      '1.2.0',
    ),
    'Setext notes',
  )
  assert.equal(
    extractChangelog(
      '## [1.2.0] - 2026-12-14\n\n### 简体中文\n\n#### 新增\n\n- Newer\n\n## [1.1.0] - 2026-12-09\n\n- Older\n\n[1.2.0]: https://example.com/compare/v1.1.0...v1.2.0\n[1.1.0]: https://example.com/releases/tag/v1.1.0\n',
      '1.1.0',
    ),
    '- Older',
  )
  assert.equal(
    extractChangelog(
      '## [1.2.0]\n\n[1.2.0]: https://example.com/releases/tag/v1.2.0\n',
      '1.2.0',
    ),
    null,
  )
})

test('extract-changelog CLI writes notes and optional misses remove stale output', (t) => {
  const directory = temporary(t)
  const source = put(directory, 'CHANGELOG.md', changelog)
  const output = join(directory, 'notes.md')
  assert.equal(
    cli('extract-changelog.mjs', [
      '--version',
      '1.2.0',
      '--changelog',
      source,
      '--output',
      output,
    ]).status,
    0,
  )
  assert.equal(
    readFileSync(output, 'utf8'),
    `${extractChangelog(changelog, '1.2.0')}\n`,
  )
  assert.equal(
    cli('extract-changelog.mjs', ['--version', '1.1.0', '--changelog', source])
      .stdout,
    '- Older\n',
  )
  assert.notEqual(
    cli('extract-changelog.mjs', ['--version', '9.0.0', '--changelog', source])
      .status,
    0,
  )
  assert.equal(
    cli('extract-changelog.mjs', [
      '--version',
      '9.0.0',
      '--changelog',
      source,
      '--output',
      output,
      '--optional',
    ]).status,
    0,
  )
  assert.equal(existsSync(output), false)
  assert.notEqual(cli('extract-changelog.mjs', []).status, 0)
})

function manifestOptions(assetsDir, extra = {}) {
  return {
    version: '1.2.0',
    tag: 'v1.2.0',
    repo: 'catbuli/pivor',
    assetsDir,
    publishedAt: '2026-12-09T00:00:00.000Z',
    ...extra,
  }
}

test('release manifest includes DMG, CLI, signed updater, checksums and Tauri 2 fields', async (t) => {
  const directory = temporary(t)
  const names = [
    'Pivor_1.2.0_aarch64.dmg',
    'pivor-aarch64-apple-darwin.tar.gz',
    'pivor-aarch64-apple-darwin.app.tar.gz',
  ]
  for (const name of names) put(directory, name, name)
  put(directory, `${names[2]}.sig`, 'signed-updater\n')
  put(directory, 'SHA256SUMS.txt', 'ignored')
  const notesFile = put(
    directory,
    'release-notes.md',
    '### Added\n\n- **Local** update\n',
  )
  const manifest = await buildReleaseManifest(
    manifestOptions(directory, { notesFile }),
  )
  assert.equal(manifest.pub_date, manifest.published_at)
  assert.equal(manifest.notes, '### Added\n\n- **Local** update')
  assert.equal(
    manifest.release_url,
    'https://github.com/catbuli/pivor/releases/tag/v1.2.0',
  )
  for (const [index, kind] of ['dmg', 'cli', 'updater'].entries()) {
    const asset = manifest.assets['darwin-aarch64'][kind]
    assert.equal(asset.name, names[index])
    assert.equal(
      asset.sha256,
      createHash('sha256').update(names[index]).digest('hex'),
    )
    assert.equal(asset.size, Buffer.byteLength(names[index]))
  }
  assert.deepEqual(manifest.platforms['darwin-aarch64'], {
    url: manifest.assets['darwin-aarch64'].updater.url,
    signature: 'signed-updater',
  })
  const output = join(directory, 'latest.json')
  assert.equal(
    cli('generate-release-manifest.mjs', [
      '--version',
      '1.2.0',
      '--tag',
      'v1.2.0',
      '--repo',
      'catbuli/pivor',
      '--assets-dir',
      directory,
      '--notes-file',
      notesFile,
      '--output',
      output,
    ]).status,
    0,
  )
  assert.equal(JSON.parse(readFileSync(output)).notes, manifest.notes)
})

test('release manifest supports changelog injection, unsigned releases and universal fallback', async (t) => {
  const directory = temporary(t)
  put(directory, 'Pivor_x64.dmg', 'dmg')
  const source = put(directory, 'CHANGELOG.md', changelog)
  const unsigned = await buildReleaseManifest(
    manifestOptions(directory, { changelog: source }),
  )
  assert.equal(unsigned.notes, extractChangelog(changelog, '1.2.0'))
  assert.deepEqual(unsigned.platforms, {})
  put(directory, 'Pivor.app.tar.gz', 'app')
  put(directory, 'Pivor.app.tar.gz.sig', 'signature')
  const universal = await buildReleaseManifest(
    manifestOptions(directory, { target: 'universal-apple-darwin' }),
  )
  assert.equal(universal.notes, '')
  assert.deepEqual(
    universal.platforms['darwin-aarch64'],
    universal.platforms['darwin-x86_64'],
  )
})

test('release manifest rejects invalid metadata, duplicates and missing or orphan signatures', async (t) => {
  const directory = temporary(t)
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory)),
    /no DMG/,
  )
  put(directory, 'Pivor_aarch64.dmg', 'dmg')
  for (const extra of [
    { version: '01.2.0' },
    { tag: 'v2.0.0' },
    { repo: '../repo' },
    { repo: 'owner/..' },
    { publishedAt: 'yesterday' },
    { target: 'invalid' },
  ]) {
    await assert.rejects(
      buildReleaseManifest(manifestOptions(directory, extra)),
    )
  }
  const notesFile = put(directory, 'notes.md', '')
  const source = put(directory, 'CHANGELOG.md', changelog)
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory, { notesFile })),
    /empty/,
  )
  await assert.rejects(
    buildReleaseManifest(
      manifestOptions(directory, { notesFile, changelog: source }),
    ),
    /either/,
  )
  await assert.rejects(
    buildReleaseManifest(
      manifestOptions(directory, {
        version: '9.0.0',
        tag: 'v9.0.0',
        changelog: source,
      }),
    ),
    /not found/,
  )
  const duplicate = put(directory, 'Other_arm64.dmg', 'duplicate')
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory)),
    /Multiple dmg/,
  )
  rmSync(duplicate)
  const archive = put(directory, 'Pivor_aarch64.app.tar.gz', 'app')
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory)),
    /Missing updater signature/,
  )
  put(directory, 'Pivor_aarch64.app.tar.gz.sig', '')
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory)),
    /Empty updater signature/,
  )
  rmSync(archive)
  await assert.rejects(
    buildReleaseManifest(manifestOptions(directory)),
    /Orphan updater signature/,
  )
  assert.notEqual(cli('generate-release-manifest.mjs', []).status, 0)
})
