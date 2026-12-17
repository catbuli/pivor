use super::{ManagedChild, capture_output, read_bounded};
use pivor_core::ApiError;
use serde_json::Value;
use std::{io, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Take},
    process::{ChildStderr, ChildStdin, ChildStdout, Command},
};

pub(crate) const MAX_QUERY_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) fn query_error(message: impl Into<String>) -> ApiError {
    ApiError::new("model_query_failed", message)
}

pub(crate) fn query_timeout() -> ApiError {
    query_error("The query timed out. Check the CLI login and network connection, then try again")
}

pub(crate) async fn text_query(mut command: Command, args: &[&str]) -> Result<String, ApiError> {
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

pub(crate) struct ModelRpc {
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

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) async fn send(&mut self, value: Value) -> Result<(), ApiError> {
        let mut bytes = serde_json::to_vec(&value).map_err(crate::internal)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(crate::internal)
    }

    pub(crate) async fn next_message(&mut self) -> io::Result<Option<Value>> {
        while let Some(line) = self.output.next_line().await? {
            let output = self.output.get_ref();
            if output.get_ref().limit() == 0 && output.buffer().is_empty() {
                return Ok(None);
            }
            if let Ok(value) = serde_json::from_str(&line) {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    pub(crate) async fn exchange(
        &mut self,
        message: Value,
        accepts: impl Fn(&Value) -> bool,
    ) -> Result<Value, ApiError> {
        self.send(message).await?;
        while let Some(value) = self.next_message().await.map_err(crate::internal)? {
            if accepts(&value) {
                return Ok(value);
            }
        }
        Err(query_error(
            "The CLI query connection closed or its output exceeded the 2 MiB limit",
        ))
    }
}

pub(crate) async fn consume_stderr(stderr: ChildStderr) -> io::Result<()> {
    read_bounded(stderr, MAX_QUERY_BYTES).await.map(|_| ())
}

pub(crate) async fn stream_query<T>(
    command: Command,
    query: impl AsyncFnOnce(&mut ModelRpc) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let mut process =
        ManagedChild::spawn_with_stdin(command, Stdio::piped()).map_err(crate::internal)?;
    let mut rpc = ModelRpc::from_child(&mut process)?;
    let stderr = process
        .child
        .stderr
        .take()
        .ok_or_else(|| query_error("Could not read CLI error output"))?;
    let query = query(&mut rpc);
    tokio::pin!(query);
    let errors = consume_stderr(stderr);
    tokio::pin!(errors);
    let result = tokio::select! {
        result = &mut query => result,
        error = &mut errors => match error {
            Err(error) => Err(query_output_error(error)),
            Ok(()) => query.await,
        }
    };
    process
        .terminate_process_tree()
        .await
        .map_err(crate::internal)?;
    result
}
