import { api } from '@/api'
import type {
  CliCapabilities,
  CliId,
  CliModel,
  CliModelCatalog,
  DiscoverCliModelsRequest,
} from '@/bindings'

export const modelCatalogTtlMs = 5 * 60 * 1000
export const modelQueryDelayMs = 400

export type ModelCatalogCache = {
  get: (key: string, now?: number) => CliModelCatalog | undefined
  has: (key: string, now?: number) => boolean
  set: (key: string, catalog: CliModelCatalog, now?: number) => CliModelCatalog
  merge: (
    key: string,
    response: CliModelCatalog,
    now?: number,
  ) => CliModelCatalog
  begin: (key: string) => number
  accepts: (key: string, version: number) => boolean
}

type CacheEntry = {
  catalog: CliModelCatalog
  expiresAt: number
}

export function createModelCatalogCache(
  ttlMs = modelCatalogTtlMs,
): ModelCatalogCache {
  const entries = new Map<string, CacheEntry>()
  const versions = new Map<string, number>()
  const fresh = (key: string, now: number) => {
    const entry = entries.get(key)
    return entry && entry.expiresAt > now ? entry : undefined
  }
  return {
    get: (key, now = Date.now()) => fresh(key, now)?.catalog,
    has: (key, now = Date.now()) => fresh(key, now) !== undefined,
    set: (key, catalog, now = Date.now()) => {
      entries.set(key, { catalog, expiresAt: now + ttlMs })
      return catalog
    },
    merge: (key, response, now = Date.now()) => {
      const previous = fresh(key, now)
      const catalog = mergeModelCatalog(previous?.catalog, response)
      entries.set(key, {
        catalog,
        expiresAt: previous ? previous.expiresAt : now + ttlMs,
      })
      return catalog
    },
    begin: (key) => {
      const version = (versions.get(key) ?? 0) + 1
      versions.set(key, version)
      return version
    },
    accepts: (key, version) => versions.get(key) === version,
  }
}

export const modelCatalogCache = createModelCatalogCache()

export function modelCatalogKey(
  cliId: CliId,
  executable: string,
  resolvedPath: string | null,
) {
  return JSON.stringify([cliId, executable, resolvedPath ?? ''])
}

export function catalogOnlyModels(cliId: CliId) {
  return cliId === 'deepseek'
}

export type ModelCatalogQuery = {
  key: string
  request: DiscoverCliModelsRequest
  current: () => boolean
  publish?: (catalog: CliModelCatalog) => void
  cache?: ModelCatalogCache
  query?: (request: DiscoverCliModelsRequest) => Promise<CliModelCatalog>
}

export async function fetchModelCatalog({
  key,
  request,
  current,
  publish,
  cache = modelCatalogCache,
  query = api.cliModels,
}: ModelCatalogQuery) {
  const version = cache.begin(key)
  const response = await query(request)
  if (!current() || !cache.accepts(key, version)) return undefined
  const catalog = cache.set(key, response)
  publish?.(catalog)
  return catalog
}

export async function fetchModelEfforts({
  key,
  request,
  current,
  publish,
  cache = modelCatalogCache,
  query = api.cliModels,
}: ModelCatalogQuery) {
  const version = cache.begin(key)
  const response = await query(request)
  if (!current() || !cache.accepts(key, version)) return undefined
  const catalog = cache.merge(key, response)
  publish?.(catalog)
  return catalog
}

export function mergeModelCatalog(
  base: CliModelCatalog | undefined,
  response: CliModelCatalog,
): CliModelCatalog {
  if (!base) return response
  const previousDefault =
    base.default_model !== response.default_model ? base.default_model : null
  const confirmed = new Map(
    base.models
      .filter(
        (model) =>
          model.id !== previousDefault &&
          model.reasoning_efforts_known === true,
      )
      .map((model) => [model.id, model]),
  )
  const reusable = (model: CliModel) =>
    model.reasoning_efforts_known === false && confirmed.has(model.id)
  if (!response.models.some(reusable)) return response
  return {
    ...response,
    models: response.models.map((model) => {
      const previous = confirmed.get(model.id)
      return reusable(model) && previous
        ? {
            ...model,
            reasoning_efforts: previous.reasoning_efforts,
            default_reasoning_effort: previous.default_reasoning_effort,
            reasoning_efforts_known: true,
          }
        : model
    }),
  }
}

export function selectCatalogModel(
  catalog: CliModelCatalog | undefined,
  model: string | null | undefined,
  fallbackModel?: string | null,
): CliModel | undefined {
  const id = model?.trim() || fallbackModel || catalog?.default_model
  return id ? catalog?.models.find((item) => item.id === id) : undefined
}

export type ReasoningEffortState =
  'known' | 'loading' | 'unknown' | 'unsupported' | 'legacy'

export type ReasoningEffortOptions = {
  state: ReasoningEffortState
  efforts: string[]
}

export function reasoningEffortOptions({
  cliId,
  model,
  catalog,
  capabilities,
  loading = false,
}: {
  cliId: CliId
  model: CliModel | undefined
  catalog?: CliModelCatalog
  capabilities?: CliCapabilities
  loading?: boolean
}): ReasoningEffortOptions {
  if (
    model?.reasoning_efforts_known === false ||
    (!model && catalogOnlyModels(cliId))
  )
    return loading
      ? { state: 'loading', efforts: [] }
      : { state: 'unknown', efforts: [] }
  if (!model)
    return {
      state: 'legacy',
      efforts:
        catalog?.reasoning_efforts ?? capabilities?.reasoning_efforts ?? [],
    }
  if (model.reasoning_efforts_known === true && !model.reasoning_efforts.length)
    return { state: 'unsupported', efforts: [] }
  return {
    state: model.reasoning_efforts_known === true ? 'known' : 'legacy',
    efforts: model.reasoning_efforts,
  }
}

export type ModelChangeOutcome = 'keep' | 'clear' | 'pending'

export function modelChangeEffort(
  cliId: CliId,
  model: CliModel | undefined,
  effort: string | null | undefined,
  catalog?: CliModelCatalog,
): ModelChangeOutcome {
  if (!effort || (!model && catalogOnlyModels(cliId))) return 'keep'
  if (model?.reasoning_efforts_known === false) return 'pending'
  const allowed = model?.reasoning_efforts ?? catalog?.reasoning_efforts
  return allowed && !allowed.includes(effort) ? 'clear' : 'keep'
}

export function effortUnsupported(
  model: CliModel | undefined,
  effort: string | null | undefined,
) {
  return (
    !!model &&
    model.reasoning_efforts_known === true &&
    !!effort &&
    !model.reasoning_efforts.includes(effort)
  )
}

export type PendingEffort = {
  model: string
  effort: string
}

export function settlePendingEffort(
  pending: PendingEffort | null,
  model: CliModel | undefined,
  effort: string | null | undefined,
  lookupPending: boolean,
): ModelChangeOutcome {
  if (!effort || pending?.effort !== effort || pending.model !== model?.id)
    return 'keep'
  if (effortUnsupported(model, effort)) return 'clear'
  return model.reasoning_efforts_known === false && lookupPending
    ? 'pending'
    : 'keep'
}

export function isLegacyBareModel(
  cliId: CliId,
  model: string | null | undefined,
) {
  const value = model?.trim()
  return catalogOnlyModels(cliId) && !!value && !value.includes('/')
}

export function routedModelLabel(id: string, name: string): string {
  const slash = id.indexOf('/')
  if (slash < 1) return name || id
  const provider = id
    .slice(0, slash)
    .replace(/%(2F|25)/g, (_, code) => (code === '2F' ? '/' : '%'))
  const label = name.trim() || id.slice(slash + 1)
  return label.includes(provider) ? label : `${label} · ${provider}`
}
