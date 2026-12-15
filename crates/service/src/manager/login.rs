use super::TaskManager;
use crate::{
    adapters::{self, CliLoginError, CliLoginMethod},
    executables::ExecutableEnvironment,
    process::capture_output,
};
use pivor_core::{
    ApiError, CliAccountAuth, CliAccountRequest, CliId, CliLoginRequest, CliLoginResult,
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

const LOGIN_TIMEOUT: Duration = Duration::from_secs(315);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(15);
const LOGIN_OUTPUT_LIMIT: u64 = 64 * 1024;

impl TaskManager {
    pub async fn cli_login(&self, request: CliLoginRequest) -> Result<CliLoginResult, ApiError> {
        let id = request.cli_id;
        let environment = self.executable_environment(false).await;
        let (executable, auth) = self
            .account_executable(id, &request.resolved_path, &environment)
            .await?;
        let method = adapters::login_method(auth, request.provider.as_deref())?;
        let _login = self.0.cli_logins[&id].try_lock().map_err(account_busy)?;
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = self.run_cli_login(id, &executable, &environment, method) => result,
        }
    }

    pub async fn cli_account(
        &self,
        request: CliAccountRequest,
    ) -> Result<Option<&'static str>, ApiError> {
        let environment = self.executable_environment(false).await;
        let (_, auth) = self
            .account_executable(request.cli_id, &request.resolved_path, &environment)
            .await?;
        adapters::cli_account_provider(auth, environment.home.as_deref()).await
    }

    pub async fn cli_logout(&self, request: CliAccountRequest) -> Result<(), ApiError> {
        let id = request.cli_id;
        let environment = self.executable_environment(false).await;
        let (executable, auth) = self
            .account_executable(id, &request.resolved_path, &environment)
            .await?;
        let _login = self.0.cli_logins[&id].try_lock().map_err(account_busy)?;
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = self.run_cli_logout(id, &executable, &environment, auth) => result,
        }
    }

    async fn run_cli_logout(
        &self,
        id: CliId,
        executable: &Path,
        environment: &ExecutableEnvironment,
        auth: CliAccountAuth,
    ) -> Result<(), ApiError> {
        let directory = tempfile::tempdir().map_err(|_| logout_error())?;
        let mut command = environment.command(id, executable, directory.path());
        adapters::configure_cli_logout(auth, &mut command);
        let output = capture_output(command, LOGIN_OUTPUT_LIMIT, Some(LOGOUT_TIMEOUT))
            .await
            .map_err(|_| logout_error())?;
        if adapters::confirm_cli_logout(auth, &output) {
            Ok(())
        } else {
            Err(logout_error())
        }
    }

    async fn run_cli_login(
        &self,
        id: CliId,
        executable: &Path,
        environment: &ExecutableEnvironment,
        method: CliLoginMethod,
    ) -> Result<CliLoginResult, ApiError> {
        let directory = tempfile::tempdir().map_err(|_| CliLoginError::Failed)?;
        let mut command = environment.command(id, executable, directory.path());
        method.configure(&mut command);
        let output = capture_output(command, LOGIN_OUTPUT_LIMIT, Some(LOGIN_TIMEOUT))
            .await
            .map_err(|error| match error.kind() {
                ErrorKind::TimedOut => CliLoginError::TimedOut,
                _ => CliLoginError::Failed,
            })?;
        method.result(&output).map_err(ApiError::from)
    }

    async fn account_executable(
        &self,
        id: CliId,
        resolved_path: &str,
        environment: &ExecutableEnvironment,
    ) -> Result<(PathBuf, CliAccountAuth), ApiError> {
        let executable = self
            .settings()
            .await?
            .clis
            .into_iter()
            .find(|cli| cli.id == id && cli.enabled)
            .and_then(|cli| environment.resolve(id, &cli.executable))
            .ok_or_else(|| {
                ApiError::new(
                    "cli_login_unavailable",
                    "Enable and configure the CLI first",
                )
            })?;
        if executable.to_string_lossy() != resolved_path {
            return Err(ApiError::new(
                "config_changed",
                "The executable changed. Refresh settings before managing the account",
            ));
        }

        let executable = executable.canonicalize().map_err(|_| {
            ApiError::new("cli_login_unavailable", "The CLI executable is unavailable")
        })?;
        let auth = adapters::account_auth(id, Some(&executable)).ok_or_else(|| {
            ApiError::new(
                "unsupported_capability",
                "Pivor does not support account authorization for this CLI entry point",
            )
        })?;
        Ok((executable, auth))
    }
}

fn account_busy(_: tokio::sync::TryLockError) -> ApiError {
    ApiError::new(
        "cli_login_busy",
        "An account operation for this CLI is already in progress",
    )
}

fn logout_error() -> ApiError {
    ApiError::new("cli_logout_failed", "The CLI did not confirm sign-out")
}

impl From<CliLoginError> for ApiError {
    fn from(error: CliLoginError) -> Self {
        match error {
            CliLoginError::Failed => {
                Self::new("cli_login_failed", "The CLI could not complete login")
            }
            CliLoginError::TimedOut => {
                Self::new("cli_login_timeout", "CLI authorization timed out")
            }
            CliLoginError::InvalidResponse => Self::new(
                "cli_login_invalid_response",
                "The CLI did not confirm the requested login",
            ),
            CliLoginError::ModelUpdateFailed => Self::new(
                "cli_login_model_update_failed",
                "The CLI saved authorization but could not update the default model",
            ),
        }
    }
}
