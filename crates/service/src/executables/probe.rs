use super::ExecutableEnvironment;
use pivor_core::CliId;
use std::{
    io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

const VERSION_TIMEOUT: Duration = Duration::from_secs(30);
const STATUS_WAIT: Duration = Duration::from_secs(1);
const AUXILIARY_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const STARTUP_SUCCESS_TTL: Duration = Duration::from_secs(300);
pub(super) const STARTUP_FAILURE_TTL: Duration = Duration::from_secs(15);
const MAX_PROBE_OUTPUT: u64 = 64 * 1024;

pub(super) type SharedStartupCheck = Arc<Mutex<Option<CachedStartupCheck>>>;

#[derive(Debug, Clone)]
pub(crate) enum StartupCheck {
    Checking,
    Verified(Option<String>),
    TimedOut(Duration),
}

impl StartupCheck {
    pub fn timeout_secs(&self) -> Option<u32> {
        match self {
            Self::Checking | Self::Verified(_) => None,
            Self::TimedOut(duration) => Some(duration.as_secs() as u32),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::Checking => "CLI version check in progress".into(),
            Self::Verified(_) => "CLI startup check passed. Login and task protocol will be verified when a task runs".into(),
            Self::TimedOut(duration) => format!("CLI version check timed out after {} seconds", duration.as_secs_f64()),
        }
    }
}

pub(super) struct CachedStartupCheck {
    pub(super) checked_at: Instant,
    fingerprint: Option<(SystemTime, u64)>,
    result: Result<StartupCheck, String>,
}

fn version_number(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes)
        .ok()?
        .lines()
        .take(4)
        .flat_map(|line| line.split_ascii_whitespace().take(5))
        .filter(|token| token.len() <= 64)
        .map(|token| token.trim_matches(['(', ')', ',', '"']))
        .map(|token| token.strip_prefix('v').unwrap_or(token))
        .find(|token| semver::Version::parse(token).is_ok())
        .map(str::to_owned)
}

impl ExecutableEnvironment {
    async fn startup_check(&self, id: CliId, executable: &Path) -> SharedStartupCheck {
        self.startup_checks
            .lock()
            .await
            .entry((id, executable.to_path_buf()))
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    }

    pub(crate) async fn startup_status(
        self: &Arc<Self>,
        id: CliId,
        executable: &Path,
        stopping: CancellationToken,
    ) -> Result<StartupCheck, String> {
        let check = self.startup_check(id, executable).await;
        let Ok(mut cached) = check.try_lock_owned() else {
            return Ok(StartupCheck::Checking);
        };
        let environment = self.clone();
        let executable = executable.to_owned();
        let mut probe = Box::pin(async move {
            environment
                .check_cached_startup(id, &executable, &mut cached)
                .await
        });
        if let Ok(result) = tokio::time::timeout(STATUS_WAIT, &mut probe).await {
            return result;
        }
        tokio::spawn(async move {
            tokio::select! {
                _ = stopping.cancelled() => {}
                _ = probe => {}
            }
        });
        Ok(StartupCheck::Checking)
    }

    pub(crate) async fn check_startup(
        &self,
        id: CliId,
        executable: &Path,
    ) -> Result<StartupCheck, String> {
        let check = self.startup_check(id, executable).await;
        let mut cached = check.lock().await;
        self.check_cached_startup(id, executable, &mut cached).await
    }

    async fn check_cached_startup(
        &self,
        id: CliId,
        executable: &Path,
        cached: &mut Option<CachedStartupCheck>,
    ) -> Result<StartupCheck, String> {
        let fingerprint = std::fs::metadata(executable)
            .ok()
            .and_then(|metadata| Some((metadata.modified().ok()?, metadata.len())));
        if let Some(value) = cached.as_ref()
            && fingerprint.is_some()
            && value.fingerprint == fingerprint
            && value.checked_at.elapsed()
                < if matches!(value.result, Ok(StartupCheck::Verified(_))) {
                    STARTUP_SUCCESS_TTL
                } else {
                    STARTUP_FAILURE_TTL
                }
        {
            return value.result.clone();
        }
        let result = self.probe_startup(id, executable, VERSION_TIMEOUT).await;
        *cached = Some(CachedStartupCheck {
            checked_at: Instant::now(),
            fingerprint,
            result: result.clone(),
        });
        result
    }

    pub(super) async fn probe_startup(
        &self,
        id: CliId,
        executable: &Path,
        timeout: Duration,
    ) -> Result<StartupCheck, String> {
        let output = self
            .probe_output(
                id,
                executable,
                &["--version"],
                timeout,
                None,
                MAX_PROBE_OUTPUT,
            )
            .await;
        let (stdout, stderr) = match output {
            Ok(output) => output,
            Err(error) => {
                if let Some(timeout) = error
                    .get_ref()
                    .and_then(|error| error.downcast_ref::<crate::process::CommandTimeout>())
                {
                    return Ok(StartupCheck::TimedOut(timeout.0));
                }
                return Err(error.to_string());
            }
        };
        if stdout.iter().chain(&stderr).all(u8::is_ascii_whitespace) {
            return Err("The CLI returned no version information. Check that the executable supports --version".into());
        }
        Ok(StartupCheck::Verified(
            version_number(&stdout).or_else(|| version_number(&stderr)),
        ))
    }

    pub async fn help_output(
        &self,
        id: CliId,
        executable: &Path,
        args: &[&str],
    ) -> Result<String, String> {
        let (stdout, stderr) = self
            .probe_output(
                id,
                executable,
                args,
                AUXILIARY_COMMAND_TIMEOUT,
                None,
                MAX_PROBE_OUTPUT,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "{}\n{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        ))
    }

    pub async fn configuration_output(
        &self,
        id: CliId,
        executable: &Path,
        args: &[&str],
        cwd: &Path,
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        self.probe_output(
            id,
            executable,
            args,
            AUXILIARY_COMMAND_TIMEOUT,
            Some(cwd),
            2 * 1024 * 1024,
        )
        .await
        .map_err(|error| error.to_string())
    }

    async fn probe_output(
        &self,
        id: CliId,
        executable: &Path,
        args: &[&str],
        timeout: Duration,
        cwd: Option<&Path>,
        max_output: u64,
    ) -> io::Result<(Vec<u8>, Vec<u8>)> {
        let directory;
        let cwd = match cwd {
            Some(cwd) => cwd,
            None => {
                directory = tempfile::tempdir().map_err(|error| {
                    io::Error::other(format!("Could not create the check directory: {error}"))
                })?;
                directory.path()
            }
        };
        let mut command = self.command(id, executable, cwd);
        command.args(args);
        let output = crate::process::capture_output(command, max_output, Some(timeout)).await?;
        if !output.status.success() {
            let detail =
                if args == ["--version"] && output.stderr.iter().all(u8::is_ascii_whitespace) {
                    &output.stdout
                } else {
                    &output.stderr
                };
            return Err(io::Error::other(cli_exit_reason(
                Some(output.status),
                &String::from_utf8_lossy(detail),
            )));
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
