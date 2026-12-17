pub(crate) use crate::process::model_query::query_error;
#[cfg(all(test, unix))]
pub(crate) use crate::process::model_query::text_query;
use crate::{
    adapters::{
        self,
        deepseek::model::{ModelRoute, resolve_model, unsupported_model},
    },
    executables::ExecutableEnvironment,
    files, service_log,
};
use pivor_core::{ApiError, CliId, CliModelCatalog, ServiceLogLevel};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::Instant};

const QUERY_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_CACHE_ENTRIES: usize = 32;
const DEEPSEEK_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
struct CacheEntry {
    queried_at: Option<Instant>,
    expires_at: Option<Instant>,
    catalog: CliModelCatalog,
}

impl CacheEntry {
    fn fresh(&self, now: Instant) -> bool {
        self.expires_at.is_none_or(|expires| now < expires)
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedModelEntry {
    key: ModelKey,
    catalog: CliModelCatalog,
}

#[derive(Default)]
pub(crate) struct ModelDiscovery {
    cache_path: Option<PathBuf>,
    cache: Mutex<HashMap<ModelKey, CacheEntry>>,
    queries: Mutex<HashMap<ModelKey, Weak<Mutex<()>>>>,
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct ModelKey {
    id: CliId,
    executable: String,
    path: Option<PathBuf>,
    execution_root: Option<PathBuf>,
    size: Option<u64>,
    modified: Option<(u64, u32)>,
}

impl ModelDiscovery {
    pub(crate) fn with_cache_path(cache_path: PathBuf) -> Self {
        let entries = load_persisted_cache(&cache_path);
        Self {
            cache_path: Some(cache_path),
            cache: Mutex::new(entries),
            queries: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) async fn query(
        &self,
        id: CliId,
        executable: &str,
        environment: &ExecutableEnvironment,
        refresh: bool,
        model: Option<&str>,
    ) -> Result<CliModelCatalog, ApiError> {
        self.query_with_timeout(id, executable, environment, refresh, model, QUERY_TIMEOUT)
            .await
    }

    async fn query_with_timeout(
        &self,
        id: CliId,
        executable: &str,
        environment: &ExecutableEnvironment,
        refresh: bool,
        model: Option<&str>,
        timeout: Duration,
    ) -> Result<CliModelCatalog, ApiError> {
        if id == CliId::Zcode {
            return Ok(adapters::zcode_model_catalog(environment.home.as_deref()).await);
        }
        let model = if id == CliId::Deepseek {
            model
                .map(ModelRoute::parse)
                .transpose()?
                .map(|route| route.id())
        } else {
            None
        };
        let model = model.as_deref();
        let requested_at = Instant::now();
        let key = cache_key(id, executable, environment);
        let gate = {
            let mut queries = self.queries.lock().await;
            queries.retain(|_, value| value.strong_count() > 0);
            let gate = queries
                .get(&key)
                .and_then(Weak::upgrade)
                .unwrap_or_default();
            queries.insert(key.clone(), Arc::downgrade(&gate));
            gate
        };
        let _query = gate.lock().await;
        let previous = self.cache.lock().await.get(&key).cloned();
        let reusable = previous.as_ref().filter(|entry| {
            entry.fresh(Instant::now())
                && (!refresh
                    || entry
                        .queried_at
                        .is_some_and(|queried| queried >= requested_at))
        });
        if let Some(entry) = reusable {
            if let Some(model) = model {
                let selected = entry.catalog.models.iter().find(|entry| entry.id == model);
                if selected.is_some_and(|entry| entry.reasoning_efforts_known == Some(true)) {
                    return Ok(entry.catalog.clone());
                }
                if selected.is_none() {
                    return Err(unsupported_model());
                }
            } else {
                return Ok(entry.catalog.clone());
            }
        }
        let path = key.path.as_deref().ok_or_else(|| {
            ApiError::new(
                "cli_unavailable",
                "CLI not found. Check the path and retry the model query",
            )
        })?;
        let mut catalog = adapters::query_models(id, path, environment, model, timeout).await?;
        let queried_at = Instant::now();
        let (queried_at, expires_at) = if id == CliId::Deepseek {
            if let Some(base) = reusable.filter(|entry| entry.fresh(queried_at)) {
                merge_deepseek_efforts(&mut catalog, &base.catalog);
                (base.queried_at, base.expires_at)
            } else {
                (Some(queried_at), Some(queried_at + DEEPSEEK_TTL))
            }
        } else {
            (Some(queried_at), None)
        };
        let persisted = {
            let mut cache = self.cache.lock().await;
            cache.insert(
                key.clone(),
                CacheEntry {
                    queried_at,
                    expires_at,
                    catalog: catalog.clone(),
                },
            );
            while cache.len() > MAX_CACHE_ENTRIES {
                let oldest = cache
                    .iter()
                    .filter(|(existing, _)| *existing != &key)
                    .min_by_key(|(_, entry)| entry.queried_at)
                    .map(|(existing, _)| existing.clone());
                let Some(oldest) = oldest else {
                    break;
                };
                cache.remove(&oldest);
            }
            self.cache_path
                .as_ref()
                .filter(|_| id != CliId::Deepseek)
                .map(|_| {
                    cache
                        .iter()
                        .filter(|(entry_key, _)| entry_key.id != CliId::Deepseek)
                        .map(|(entry_key, entry)| PersistedModelEntry {
                            key: entry_key.clone(),
                            catalog: entry.catalog.clone(),
                        })
                        .collect::<Vec<_>>()
                })
        };
        if let (Some(cache_path), Some(entries)) = (self.cache_path.clone(), persisted) {
            let _ =
                service_log::spawn_blocking(move || save_persisted_cache(&cache_path, &entries))
                    .await;
        }
        Ok(catalog)
    }

    pub(crate) async fn resolve_deepseek_model(
        &self,
        executable: &str,
        environment: &ExecutableEnvironment,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Option<String>, ApiError> {
        if model.is_none() && effort.is_none() {
            return Ok(None);
        }
        let model = model
            .map(ModelRoute::parse)
            .transpose()?
            .map(|route| route.id());
        let catalog = self
            .query(
                CliId::Deepseek,
                executable,
                environment,
                false,
                effort.and(model.as_deref()),
            )
            .await?;
        resolve_model(&catalog, model.as_deref(), effort).map(Some)
    }

    pub(crate) async fn cached_efforts(
        &self,
        id: CliId,
        executable: &str,
        environment: &ExecutableEnvironment,
    ) -> Vec<String> {
        if id == CliId::Zcode {
            return adapters::zcode_reasoning_levels();
        }
        let key = cache_key(id, executable, environment);
        self.cache
            .lock()
            .await
            .get(&key)
            .filter(|entry| entry.fresh(Instant::now()))
            .map(|entry| entry.catalog.reasoning_efforts.clone())
            .unwrap_or_default()
    }
}

fn merge_deepseek_efforts(catalog: &mut CliModelCatalog, previous: &CliModelCatalog) {
    for model in &mut catalog.models {
        if model.reasoning_efforts_known != Some(true)
            && previous.default_model.as_deref() != Some(model.id.as_str())
            && let Some(previous) = previous
                .models
                .iter()
                .find(|entry| entry.id == model.id && entry.reasoning_efforts_known == Some(true))
        {
            model
                .reasoning_efforts
                .clone_from(&previous.reasoning_efforts);
            model
                .default_reasoning_effort
                .clone_from(&previous.default_reasoning_effort);
            model.reasoning_efforts_known = Some(true);
        }
        for effort in &model.reasoning_efforts {
            if !catalog.reasoning_efforts.contains(effort) {
                catalog.reasoning_efforts.push(effort.clone());
            }
        }
    }
}

fn cache_key(id: CliId, executable: &str, environment: &ExecutableEnvironment) -> ModelKey {
    let path = environment.resolve(id, executable);
    let metadata = path.as_deref().and_then(|path| path.metadata().ok());
    ModelKey {
        id,
        executable: executable.into(),
        path,
        execution_root: environment.directories(id).execution,
        size: metadata.as_ref().map(std::fs::Metadata::len),
        modified: metadata
            .and_then(|value| value.modified().ok())
            .and_then(timestamp_parts),
    }
}

fn timestamp_parts(time: SystemTime) -> Option<(u64, u32)> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| (duration.as_secs(), duration.subsec_nanos()))
}

fn load_persisted_cache(path: &Path) -> HashMap<ModelKey, CacheEntry> {
    let Ok(bytes) = fs::read(path) else {
        return HashMap::new();
    };
    let Ok(entries) = serde_json::from_slice::<Vec<PersistedModelEntry>>(&bytes) else {
        return HashMap::new();
    };
    entries
        .into_iter()
        .filter(|entry| entry.key.id != CliId::Deepseek)
        .take(MAX_CACHE_ENTRIES)
        .map(|entry| {
            (
                entry.key,
                CacheEntry {
                    queried_at: None,
                    expires_at: None,
                    catalog: entry.catalog,
                },
            )
        })
        .collect()
}

fn save_persisted_cache(path: &Path, entries: &[PersistedModelEntry]) {
    let Some(directory) = path.parent() else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec(entries) else {
        return;
    };
    if let Err(error) = fs::create_dir_all(directory)
        .and_then(|()| files::stage_file(directory, &bytes))
        .and_then(|staged| staged.persist(path).map_err(|error| error.error))
    {
        service_log::record(
            ServiceLogLevel::Warn,
            "service/models",
            "Could not save cached CLI model catalog",
            Some(format!(
                "{} | {}",
                path.display(),
                service_log::io_detail(&error)
            )),
        );
    }
}

pub(crate) fn valid_override(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

#[cfg(all(test, unix))]
mod tests;
