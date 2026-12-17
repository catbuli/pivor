use pivor_core::{ApiError, MAX_LOG_BYTES, MAX_OUTPUT_BYTES};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{ChildStderr, ChildStdout},
    sync::mpsc,
    task::JoinHandle,
};

#[cfg(test)]
mod tests;

const MAX_STDOUT_LINE_BYTES: usize = 2 * MAX_LOG_BYTES;
pub(super) const DEEPSEEK_ACP_EOF: &str = "deepseek_acp_eof";
pub(super) type OutputEvent = Result<(bool, String, bool), ApiError>;

pub(super) struct OutputPipes {
    pub(super) receiver: mpsc::Receiver<OutputEvent>,
    pub(super) readers: OutputReaders,
}

pub(super) struct OutputReaders([JoinHandle<()>; 2]);

impl Drop for OutputReaders {
    fn drop(&mut self) {
        for reader in &self.0 {
            reader.abort();
        }
    }
}

pub(super) fn open(stdout: ChildStdout, stderr: ChildStderr, deepseek_acp: bool) -> OutputPipes {
    let (sender, receiver) = mpsc::channel(4);
    let stdout_sender = sender.clone();
    let readers = OutputReaders([
        tokio::spawn(async move {
            if read_lines(stdout, stdout_sender.clone(), false).await && deepseek_acp {
                let _ = stdout_sender
                    .send(Err(ApiError::new(
                        DEEPSEEK_ACP_EOF,
                        "Harness ACP output closed before the session finished",
                    )))
                    .await;
            }
        }),
        tokio::spawn(async move {
            read_lines(stderr, sender, true).await;
        }),
    ]);
    OutputPipes { receiver, readers }
}

async fn read_lines(
    mut input: impl AsyncRead + Unpin,
    sender: mpsc::Sender<OutputEvent>,
    stderr: bool,
) -> bool {
    let line_limit = if stderr {
        MAX_OUTPUT_BYTES
    } else {
        MAX_STDOUT_LINE_BYTES
    };
    let mut chunk = [0u8; 8192];
    let mut line = Vec::new();
    let mut truncated = false;
    loop {
        let count = match input.read(&mut chunk).await {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) => {
                let stream = if stderr { "stderr" } else { "stdout" };
                let _ = sender
                    .send(Err(ApiError::new(
                        "cli_output_error",
                        format!("Could not read CLI {stream}: {error}"),
                    )))
                    .await;
                return false;
            }
        };
        for byte in &chunk[..count] {
            if *byte == b'\n' {
                let event = output_event(stderr, &line, truncated);
                let failed = event.is_err();
                if sender.send(event).await.is_err() || failed {
                    return false;
                }
                line.clear();
                truncated = false;
            } else if line.len() < line_limit {
                line.push(*byte);
            } else {
                truncated = true;
            }
        }
    }
    if !line.is_empty() || truncated {
        let event = output_event(stderr, &line, truncated);
        let reached_eof = event.is_ok();
        return sender.send(event).await.is_ok() && reached_eof;
    }
    true
}

fn output_event(stderr: bool, line: &[u8], truncated: bool) -> OutputEvent {
    let text = if stderr {
        String::from_utf8_lossy(line).into_owned()
    } else {
        if truncated {
            return Err(ApiError::new(
                "cli_output_error",
                format!(
                    "CLI stdout line exceeds the {} KiB limit. The task result could not be verified",
                    MAX_STDOUT_LINE_BYTES / 1024
                ),
            ));
        }
        std::str::from_utf8(line)
            .map_err(|_| {
                ApiError::new(
                    "cli_output_error",
                    "CLI stdout contains invalid UTF-8. The task result could not be verified",
                )
            })?
            .to_owned()
    };
    Ok((stderr, text, truncated))
}
