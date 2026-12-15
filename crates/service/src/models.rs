use crate::{
    adapters,
    executables::ExecutableEnvironment,
    process::{ManagedChild, capture_output, read_bounded},
};
use pivor_core::{ApiError, CliId, CliModelCatalog};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Take},
    process::{ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::Instant,
};

const MAX_QUERY_BYTES: u64 = 2 * 1024 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(25);
const CACHE_DURATION: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct ModelDiscovery {
    cache: Mutex<HashMap<ModelKey, (Instant, CliModelCatalog)>>,
    queries: Mutex<HashMap<ModelKey, Weak<Mutex<()>>>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ModelKey {
    id: CliId,
    executable: String,
    path: Option<PathBuf>,
    execution_root: Option<PathBuf>,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

impl ModelDiscovery {
    pub async fn query(
        &self,
        id: CliId,
        executable: &str,
        environment: &ExecutableEnvironment,
        refresh: bool,
    ) -> Result<CliModelCatalog, ApiError> {
        if id == CliId::Zcode {
            return Ok(adapters::zcode_model_catalog(environment.home.as_deref()).await);
        }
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
        if let Some((queried, catalog)) = self.cache.lock().await.get(&key)
            && ((!refresh && queried.elapsed() < CACHE_DURATION) || *queried >= requested_at)
        {
            return Ok(catalog.clone());
        }
        let catalog = if !adapters::supports_model_override(id)
            && !adapters::supports_reasoning_override(id)
        {
            adapters::unavailable_model_catalog(id)
        } else {
            let path = key.path.as_deref().ok_or_else(|| {
                ApiError::new(
                    "agent_unavailable",
                    "CLI not found. Check the path and retry the model query",
                )
            })?;
            let directory = tempfile::tempdir().map_err(crate::internal)?;
            let command = environment.command(id, path, directory.path());
            let help = environment.command(id, path, directory.path());
            tokio::time::timeout(QUERY_TIMEOUT, adapters::query_models(id, command, help))
                .await
                .map_err(|_| query_error("The query timed out. Check the CLI login and network connection, then try again"))??
        };
        let mut cache = self.cache.lock().await;
        cache.retain(|_, (time, _)| time.elapsed() < CACHE_DURATION);
        cache.insert(key, (Instant::now(), catalog.clone()));
        Ok(catalog)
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
            .filter(|(time, _)| time.elapsed() < CACHE_DURATION)
            .map(|(_, catalog)| catalog.reasoning_efforts.clone())
            .unwrap_or_default()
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
        modified: metadata.and_then(|value| value.modified().ok()),
    }
}

pub fn query_error(message: impl Into<String>) -> ApiError {
    ApiError::new("model_query_failed", message)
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
}

pub async fn stream_query(mut command: Command, id: CliId) -> Result<CliModelCatalog, ApiError> {
    if id == CliId::Codex {
        command.arg("app-server");
    }
    let mut process =
        ManagedChild::spawn_with_stdin(command, Stdio::piped()).map_err(crate::internal)?;
    let mut rpc = ModelRpc {
        input: process
            .child
            .stdin
            .take()
            .ok_or_else(|| query_error("Could not send the CLI query"))?,
        output: BufReader::new(
            process
                .child
                .stdout
                .take()
                .ok_or_else(|| query_error("Could not read the CLI query response"))?
                .take(MAX_QUERY_BYTES + 1),
        )
        .lines(),
        next_id: 0,
    };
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
