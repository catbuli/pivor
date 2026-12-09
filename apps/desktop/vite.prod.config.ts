import { defineConfig, mergeConfig } from 'vite'
import baseConfig from './vite.base.config.ts'

export default defineConfig(
  mergeConfig(baseConfig, {
    build: {
      outDir: 'dist',
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [
              {
                name: 'react',
                test: /\/node_modules\/(?:react|react-dom|scheduler)\//,
              },
            ],
          },
        },
      },
    },
  }),
)
