use crate::{
    adapters,
    executables::ExecutableEnvironment,
    files,
    process::{ManagedChild, capture_output, read_bounded},
    service_log,
};
use pivor_core::{ApiError, CliId, CliModelCatalog, ServiceLogLevel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Take},
    process::{ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::Instant,
};

pub(crate) const MAX_QUERY_BYTES: u64 = 2 * 1024 * 1024;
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
pub struct ModelDiscovery {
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
    pub fn with_cache_path(cache_path: PathBuf) -> Self {
        let entries = load_persisted_cache(&cache_path);
        Self {
            cache_path: Some(cache_path),
            cache: Mutex::new(entries),
            queries: Mutex::new(HashMap::new()),
        }
    }

    pub async fn query(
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
                .map(adapters::deepseek::model::ModelRoute::parse)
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
                    return Err(unsupported_deepseek_model());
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
            .map(adapters::deepseek::model::ModelRoute::parse)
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
        let selected = model
            .as_deref()
            .or(catalog.default_model.as_deref())
            .and_then(|id| catalog.models.iter().find(|model| model.id == id))
            .ok_or_else(unsupported_deepseek_model)?;
        if let Some(effort) = effort
            && (selected.reasoning_efforts_known != Some(true)
                || !selected
                    .reasoning_efforts
                    .iter()
                    .any(|value| value == effort))
        {
            return Err(ApiError::new(
                "unsupported_reasoning_effort",
                "The selected DeepSeek model route does not advertise this reasoning effort. Refresh the model list and choose again",
            ));
        }
        Ok(Some(selected.id.clone()))
    }

    pub async fn cached_efforts(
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

pub(crate) fn unsupported_deepseek_model() -> ApiError {
    ApiError::new(
        "unsupported_model_override",
        "The selected DeepSeek model route was not found in the Harness model catalog",
    )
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

pub fn query_error(message: impl Into<String>) -> ApiError {
    ApiError::new("model_query_failed", message)
}

pub(crate) fn query_timeout() -> ApiError {
    query_error("The query timed out. Check the CLI login and network connection, then try again")
}

pub async fn text_query(mut command: Command, args: &[&str]) -> Result<String, ApiError> {
    command.args(args);
    let output = capture_output(command, MAX_QUERY_BYTES, None)
        .await
        .map_err(query_output_error)?;
    if !output.status.success() {
        return Err(query_error(format!(
            "CLI query failed (exit code {}): {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(512)
                .collect::<String>()
        )));
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if args == ["--help"] {
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Ok(text)
}

fn query_output_error(error: io::Error) -> ApiError {
    if error.kind() == io::ErrorKind::InvalidData {
        query_error("CLI query output exceeds the 2 MiB limit")
    } else {
        crate::internal(error)
    }
}

pub struct ModelRpc {
    input: ChildStdin,
    output: Lines<BufReader<Take<ChildStdout>>>,
    next_id: u64,
}

impl ModelRpc {
    pub(crate) fn from_child(process: &mut ManagedChild) -> Result<Self, ApiError> {
        let input = process
            .child
            .stdin
            .take()
            .ok_or_else(|| query_error("Could not send the CLI query"))?;
        let output = process
            .child
            .stdout
            .take()
            .ok_or_else(|| query_error("Could not read the CLI query response"))?;
        Ok(Self {
            input,
            output: BufReader::new(output.take(MAX_QUERY_BYTES + 1)).lines(),
            next_id: 0,
        })
    }

    pub async fn notify(&mut self, method: &str, params: Value) -> Result<(), ApiError> {
        self.send(serde_json::json!({"method": method, "params": params}))
            .await
    }

    async fn send(&mut self, value: Value) -> Result<(), ApiError> {
        let mut bytes = serde_json::to_vec(&value).map_err(crate::internal)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(crate::internal)
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, ApiError> {
        self.next_id += 1;
        let id = self.next_id;
        let value = self
            .exchange(
                serde_json::json!({"id": id, "method": method, "params": params}),
                |value| value["id"] == id,
            )
            .await?;
        if let Some(error) = value.get("error") {
            return Err(query_error(
                error["message"]
                    .as_str()
                    .unwrap_or("The CLI does not support this query"),
            ));
        }
        value
            .get("result")
            .cloned()
            .ok_or_else(|| query_error("The CLI query response is missing result"))
    }

    pub async fn exchange(
        &mut self,
        message: Value,
        accepts: impl Fn(&Value) -> bool,
    ) -> Result<Value, ApiError> {
        self.send(message).await?;
        while let Some(line) = self.output.next_line().await.map_err(crate::internal)? {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if accepts(&value) {
                return Ok(value);
            }
        }
        Err(query_error(
            "The CLI query connection closed or its output exceeded the 2 MiB limit",
        ))
    }

    pub(crate) async fn acp_request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, ApiError> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }))
        .await
        .map_err(|_| query_error("Could not send the Harness ACP request"))?;
        while let Some(line) = self
            .output
            .next_line()
            .await
            .map_err(|_| query_error("Could not read the Harness ACP response"))?
        {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(method) = value["method"].as_str() {
                if method == "session/request_permission"
                    && value["jsonrpc"] == "2.0"
                    && let Some(request_id) = value
                        .get("id")
                        .filter(|id| id.is_number() || id.is_string())
                {
                    let _ = self
                        .send(serde_json::json!({
                            "jsonrpc": "2.0", "id": request_id,
                            "result": {"outcome": {"outcome": "cancelled"}}
                        }))
                        .await;
                    return Err(ApiError::new(
                        "model_query_cancelled",
                        "Harness requested unexpected permission during model discovery",
                    ));
                }
                continue;
            }
            if value["id"] != id {
                continue;
            }
            if value["jsonrpc"] == "2.0" {
                match (value.get("result"), value.get("error")) {
                    (Some(result), None) => return Ok(result.clone()),
                    (None, Some(error))
                        if error["code"].as_i64().is_some() && error["message"].is_string() =>
                    {
                        return Err(query_error(format!("Harness ACP rejected {method}")));
                    }
                    _ => {}
                }
            }
            return Err(query_error(format!(
                "Harness returned an invalid ACP response to {method}"
            )));
        }
        Err(query_error(
            "The Harness ACP connection closed or its output exceeded the 2 MiB limit",
        ))
    }
}

pub async fn stream_query(mut command: Command, id: CliId) -> Result<CliModelCatalog, ApiError> {
    if id == CliId::Codex {
        command.arg("app-server");
    }
    let mut process =
        ManagedChild::spawn_with_stdin(command, Stdio::piped()).map_err(crate::internal)?;
    let mut rpc = ModelRpc::from_child(&mut process)?;
    let stderr = process
        .child
        .stderr
        .take()
        .ok_or_else(|| query_error("Could not read CLI error output"))?;
    let query = adapters::query_stream_models(id, &mut rpc);
    tokio::pin!(query);
    let errors = read_bounded(stderr, MAX_QUERY_BYTES);
    tokio::pin!(errors);
    let result = tokio::select! {
        result = &mut query => result,
        error = &mut errors => match error {
            Err(error) => Err(query_output_error(error)),
            Ok(_) => query.await,
        }
    };
    process
        .terminate_process_tree()
        .await
        .map_err(crate::internal)?;
    result
}

pub fn effort_values(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    for value in text.split(|character: char| {
        !character.is_ascii_alphanumeric() && character != '_' && character != '-'
    }) {
        if matches!(value, "or" | "and") || value.is_empty() {
            continue;
        }
        if !values.iter().any(|current| current == value) {
            values.push(value.to_owned())
        }
    }
    values
}

pub fn valid_override(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

#[cfg(all(test, unix))]
mod tests;
