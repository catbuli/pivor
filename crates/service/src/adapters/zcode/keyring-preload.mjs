import module from 'node:module'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const keyring = '@napi-rs/keyring'
const resources =
  process.env.PIVOR_ZCODE_RESOURCES ||
  process.resourcesPath ||
  join(process.execPath, '..', '..', 'Resources')
const bundledRequire = module.createRequire(
  join(resources, 'app.asar', 'package.json'),
)

module.registerHooks?.({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context)
    } catch (error) {
      if (specifier !== keyring || error.code !== 'ERR_MODULE_NOT_FOUND')
        throw error
      return {
        url: pathToFileURL(bundledRequire.resolve(keyring)).href,
        format: 'commonjs',
        shortCircuit: true,
      }
    }
  },
})
