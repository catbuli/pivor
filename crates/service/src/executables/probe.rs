use super::ExecutableEnvironment;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::Mutex;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const STARTUP_SUCCESS_TTL: Duration = Duration::from_secs(300);
pub(super) const STARTUP_FAILURE_TTL: Duration = Duration::from_secs(15);
const MAX_PROBE_OUTPUT: u64 = 64 * 1024;

pub(super) type SharedStartupCheck = Arc<Mutex<Option<CachedStartupCheck>>>;

pub(super) struct CachedStartupCheck {
    pub(super) checked_at: Instant,
    fingerprint: Option<(SystemTime, u64)>,
    result: Result<(), String>,
}

impl ExecutableEnvironment {
    pub async fn check_startup(&self, executable: &Path) -> Result<(), String> {
        let check = self
            .startup_checks
            .lock()
            .await
            .entry(executable.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone();
        let mut cached = check.lock().await;
        let fingerprint = std::fs::metadata(executable)
            .ok()
            .and_then(|metadata| Some((metadata.modified().ok()?, metadata.len())));
        if let Some(value) = cached.as_ref()
            && fingerprint.is_some()
            && value.fingerprint == fingerprint
            && value.checked_at.elapsed()
                < if value.result.is_ok() {
                    STARTUP_SUCCESS_TTL
                } else {
                    STARTUP_FAILURE_TTL
                }
        {
            return value.result.clone();
        }
        let result = self.probe_startup(executable, STARTUP_TIMEOUT).await;
        *cached = Some(CachedStartupCheck {
            checked_at: Instant::now(),
            fingerprint,
            result: result.clone(),
        });
        result
    }

    pub(super) async fn probe_startup(
        &self,
        executable: &Path,
        timeout: Duration,
    ) -> Result<(), String> {
        let (stdout, stderr) = self
            .probe_output(executable, &["--version"], timeout, None, MAX_PROBE_OUTPUT)
            .await?;
        if stdout.iter().chain(&stderr).all(u8::is_ascii_whitespace) {
            return Err("The CLI returned no version information. Check that the executable supports --version".into());
        }
        Ok(())
    }

    pub async fn help_output(&self, executable: &Path, args: &[&str]) -> Result<String, String> {
        let (stdout, stderr) = self
            .probe_output(executable, args, STARTUP_TIMEOUT, None, MAX_PROBE_OUTPUT)
            .await?;
        Ok(format!(
            "{}\n{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        ))
    }

    pub async fn configuration_output(
        &self,
        executable: &Path,
        args: &[&str],
        cwd: &Path,
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        self.probe_output(
            executable,
            args,
            STARTUP_TIMEOUT,
            Some(cwd),
            2 * 1024 * 1024,
        )
        .await
    }

    async fn probe_output(
        &self,
        executable: &Path,
        args: &[&str],
        timeout: Duration,
        cwd: Option<&Path>,
        max_output: u64,
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        let directory;
        let cwd = match cwd {
            Some(cwd) => cwd,
            None => {
                directory = tempfile::tempdir()
                    .map_err(|error| format!("Could not create the check directory: {error}"))?;
                directory.path()
            }
        };
        let mut command = self.command(executable, cwd);
        command.args(args);
        let output = crate::process::capture_output(command, max_output, Some(timeout))
            .await
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(cli_exit_reason(
                Some(output.status),
                &String::from_utf8_lossy(&output.stderr),
            ));
        }
        Ok((output.stdout, output.stderr))
    }
}

pub fn cli_exit_error(
    executable: &Path,
    status: Option<std::process::ExitStatus>,
    stderr: &str,
) -> String {
    format!(
        "{}. Executable: {}",
        cli_exit_reason(status, stderr),
        executable.display()
    )
}

fn cli_exit_reason(status: Option<std::process::ExitStatus>, stderr: &str) -> String {
    let reason = match status.and_then(|status| status.code()) {
        Some(127) => "CLI failed (exit code 127). Check the wrapper script and its dependencies on PATH, or set the CLI path to the absolute path of the actual executable".into(),
        Some(126) => "Could not execute the CLI (exit code 126). Check its permissions, interpreter, and file format".into(),
        Some(code) => format!("CLI failed (exit code {code})"),
        None => "The CLI was terminated by a signal or returned no exit code".into(),
    };
    let detail = stderr_summary(stderr);
    if detail.is_empty() {
        reason
    } else {
        format!("{reason}. Error output: {detail}")
    }
}

fn stderr_summary(stderr: &str) -> String {
    let detail = stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    detail
        .chars()
        .filter(|ch| !ch.is_control())
        .take(512)
        .collect()
}
