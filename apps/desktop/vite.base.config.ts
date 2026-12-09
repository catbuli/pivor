import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { parse } from 'smol-toml'

const cargoManifest = parse(
  readFileSync(new URL('../../Cargo.toml', import.meta.url), 'utf8'),
) as { workspace: { package: { version: string } } }

export default defineConfig({
  define: {
    'import.meta.env.PIVOR_DESKTOP_VERSION': JSON.stringify(
      cargoManifest.workspace.package.version,
    ),
  },
  resolve: { alias: { '@': resolve(import.meta.dirname, 'src') } },
  plugins: [react(), tailwindcss()],
})
