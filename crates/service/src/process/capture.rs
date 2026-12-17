use super::ManagedChild;
use std::{
    future::{Future, pending},
    io,
    process::Output,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

#[derive(Debug)]
pub(crate) struct CommandTimeout(pub Duration);

impl std::fmt::Display for CommandTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CLI command timed out after {} seconds. Check the executable in a terminal",
            self.0.as_secs_f64()
        )
    }
}

impl std::error::Error for CommandTimeout {}

pub(crate) async fn capture_output(
    command: Command,
    max_bytes: u64,
    timeout: Option<Duration>,
) -> io::Result<Output> {
    let process = ManagedChild::spawn(command).map_err(|error| {
        io::Error::new(error.kind(), format!("Could not start the CLI: {error}"))
    })?;
    collect_output(process, max_bytes, timeout).await
}

pub(crate) async fn collect_output(
    process: ManagedChild,
    max_bytes: u64,
    timeout: Option<Duration>,
) -> io::Result<Output> {
    collect_output_until(process, max_bytes, async {
        match timeout {
            Some(timeout) => {
                tokio::time::sleep(timeout).await;
                io::Error::new(io::ErrorKind::TimedOut, CommandTimeout(timeout))
            }
            None => pending().await,
        }
    })
    .await
}

pub(crate) async fn collect_output_until(
    mut process: ManagedChild,
    max_bytes: u64,
    interrupt: impl Future<Output = io::Error>,
) -> io::Result<Output> {
    let capture = async {
        let stdout = process
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("Could not read CLI output"))?;
        let stderr = process.child.stderr.take();
        let read_stderr = async {
            match stderr {
                Some(stderr) => read_bounded(stderr, max_bytes).await,
                None => Ok(Vec::new()),
            }
        };
        let (stdout, stderr, status) = tokio::try_join!(
            read_bounded(stdout, max_bytes),
            read_stderr,
            process.wait_for_exit_and_terminate(),
        )?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    };
    let result = tokio::select! {
        biased;
        error = interrupt => Err(error),
        result = capture => result,
    };
    if result.is_err() {
        process.terminate_process_tree().await.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not clean up the CLI process: {error}"),
            )
        })?;
    }
    result
}

pub(crate) async fn read_bounded(
    input: impl AsyncRead + Unpin,
    max_bytes: u64,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(max_bytes + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("CLI output exceeds the {} KiB limit", max_bytes / 1024),
        ));
    }
    Ok(bytes)
}
