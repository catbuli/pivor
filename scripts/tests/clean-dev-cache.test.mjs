import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { needsDevClean } from '../clean-dev-cache.mjs'

function workspace(t) {
  const root = mkdtempSync(join(tmpdir(), 'pivor-dev-cache-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  return {
    target_directory: root,
    packages: [
      { targets: [{ name: 'pivor_core' }] },
      { targets: [{ name: 'pivor-desktop' }, { name: 'lifecycle' }] },
    ],
  }
}

test('skips a fresh workspace without a build directory', async (t) => {
  assert.equal(await needsDevClean(workspace(t)), false)
})

test('only counts workspace debug objects and requires exceeding the limit', async (t) => {
  const metadata = workspace(t)
  const deps = join(metadata.target_directory, 'debug', 'deps')
  mkdirSync(deps, { recursive: true })
  for (const name of [
    'pivor_core-123.abc.1.rcgu.o',
    'pivor_desktop.abc.2.rcgu.o',
    'pivor_core-123.abc.3.o',
    'pivor_core_extra-123.abc.4.rcgu.o',
    'serde-123.abc.5.rcgu.o',
  ]) {
    writeFileSync(join(deps, name), '')
  }
  mkdirSync(join(deps, 'pivor_core-123.abc.6.rcgu.o'))
  assert.equal(await needsDevClean(metadata, 2), false)
  writeFileSync(join(deps, 'lifecycle-123.abc.7.rcgu.o'), '')
  assert.equal(await needsDevClean(metadata, 2), true)
})

test('uses the configured Cargo build directory for intermediate files', async (t) => {
  const metadata = workspace(t)
  metadata.build_directory = join(metadata.target_directory, 'separate')
  const deps = join(metadata.build_directory, 'debug', 'deps')
  mkdirSync(deps, { recursive: true })
  writeFileSync(join(deps, 'pivor_desktop-123.a.b.rcgu.o'), '')
  assert.equal(await needsDevClean(metadata, 0), true)
})
