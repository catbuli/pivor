use crate::adapters;
use pivor_core::{ApiError, CliId, ExecutableCandidate, ExecutableCandidates};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tokio::{process::Command, sync::Mutex};

mod environment;
mod probe;
#[cfg(test)]
mod tests;

#[cfg(not(unix))]
use environment::ShellEnvironment;
use environment::common_bin_directories;
#[cfg(unix)]
use environment::{login_shell, user_shell_environment};
use probe::SharedStartupCheck;
pub use probe::cli_exit_error;

const MAX_CANDIDATES: usize = 16;
const CONCURRENT_CANDIDATE_CHECKS: usize = 4;

pub struct ExecutableDiscovery {
    inherited_path: Option<OsString>,
    home: Option<PathBuf>,
    #[cfg(unix)]
    shell: Option<PathBuf>,
    cached: Mutex<Option<CachedEnvironment>>,
}

struct CachedEnvironment {
    checked_at: Instant,
    environment: Arc<ExecutableEnvironment>,
}

pub struct ExecutableEnvironment {
    path: OsString,
    shell_variables: HashMap<&'static str, OsString>,
    startup_checks: Mutex<HashMap<PathBuf, SharedStartupCheck>>,
}

impl Default for ExecutableDiscovery {
    fn default() -> Self {
        Self {
            inherited_path: std::env::var_os("PATH"),
            home: directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
            #[cfg(unix)]
            shell: std::env::var_os("SHELL")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && path.is_file())
                .or_else(login_shell),
            cached: Mutex::new(None),
        }
    }
}

impl ExecutableDiscovery {
    pub async fn environment(&self, refresh: bool) -> Arc<ExecutableEnvironment> {
        let requested_at = Instant::now();
        let mut cached = self.cached.lock().await;
        if let Some(value) = cached.as_ref()
            && (!refresh || value.checked_at >= requested_at)
        {
            return value.environment.clone();
        }
        #[cfg(unix)]
        let shell = user_shell_environment(self.shell.as_deref(), self.home.as_deref())
            .await
            .unwrap_or_default();
        #[cfg(not(unix))]
        let shell = ShellEnvironment::default();
        let paths = std::iter::once(shell.path.as_os_str())
            .chain(self.inherited_path.as_deref())
            .flat_map(std::env::split_paths)
            .chain(common_bin_directories(self.home.as_deref()));
        let mut environment = ExecutableEnvironment::from_paths(paths);
        environment.shell_variables = shell.variables;
        let environment = Arc::new(environment);
        *cached = Some(CachedEnvironment {
            checked_at: Instant::now(),
            environment: environment.clone(),
        });
        environment
    }
}

impl ExecutableEnvironment {
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut unique = Vec::new();
        for path in paths {
            if path.is_absolute()
                && !unique.contains(&path)
                && std::env::join_paths([&path]).is_ok()
            {
                unique.push(path);
            }
        }
        Self {
            path: std::env::join_paths(unique).unwrap_or_default(),
            shell_variables: HashMap::new(),
            startup_checks: Mutex::new(HashMap::new()),
        }
    }

    pub fn resolve(&self, id: CliId, executable: &str) -> Option<PathBuf> {
        let candidates = if executable == id.executable() {
            adapters::executable_candidates(id)
        } else {
            Vec::new()
        };
        self.resolve_with_candidates(executable, &candidates)
    }

    fn resolve_with_candidates(&self, executable: &str, candidates: &[PathBuf]) -> Option<PathBuf> {
        self.find_candidates(executable, candidates)
            .into_iter()
            .next()
    }

    fn find_candidates(&self, executable: &str, candidates: &[PathBuf]) -> Vec<PathBuf> {
        let requested = Path::new(executable);
        if requested.is_absolute() {
            return validated_executable(requested).into_iter().collect();
        }
        if !matches!(requested.components().next(), Some(Component::Normal(_)))
            || requested.components().count() != 1
        {
            return Vec::new();
        }
        let mut paths = which::which_in_global(executable, Some(&self.path))
            .ok()
            .into_iter()
            .flatten()
            .filter(|path| supported_executable(path))
            .collect::<Vec<_>>();
        paths.extend(
            candidates
                .iter()
                .filter_map(|path| validated_executable(path)),
        );
        let mut unique = Vec::new();
        for path in paths {
            if !unique.contains(&path) {
                unique.push(path);
            }
        }
        unique
    }

    pub async fn discover(
        self: &Arc<Self>,
        id: CliId,
        executable: &str,
    ) -> Result<ExecutableCandidates, ApiError> {
        self.discover_with_candidates(id, executable, &adapters::executable_candidates(id))
            .await
    }

    async fn discover_with_candidates(
        self: &Arc<Self>,
        id: CliId,
        executable: &str,
        platform_candidates: &[PathBuf],
    ) -> Result<ExecutableCandidates, ApiError> {
        let resolved_path = self.resolve(id, executable);
        let mut paths = self.find_candidates(executable, platform_candidates);
        if executable != id.executable() {
            for path in self.find_candidates(id.executable(), platform_candidates) {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        let truncated = paths.len() > MAX_CANDIDATES;
        let mut pending = paths.into_iter().take(MAX_CANDIDATES).enumerate();
        let mut checks = tokio::task::JoinSet::new();
        let mut candidates = Vec::new();
        loop {
            while checks.len() < CONCURRENT_CANDIDATE_CHECKS {
                let Some((index, path)) = pending.next() else {
                    break;
                };
                let environment = self.clone();
                checks.spawn(async move {
                    let check = environment.check_startup(&path).await;
                    (
                        index,
                        ExecutableCandidate {
                            path: path.to_string_lossy().into_owned(),
                            startup_verified: check.is_ok(),
                            detail: match check {
                                Ok(()) => "Startup check passed. Login and task protocol will be verified when a task runs".into(),
                                Err(reason) => reason,
                            },
                        },
                    )
                });
            }
            let Some(result) = checks.join_next().await else {
                break;
            };
            candidates.push(result.map_err(crate::internal)?);
        }
        candidates.sort_by_key(|(index, _)| *index);
        Ok(ExecutableCandidates {
            resolved_path: resolved_path.map(|path| path.to_string_lossy().into_owned()),
            candidates: candidates
                .into_iter()
                .map(|(_, candidate)| candidate)
                .collect(),
            truncated,
        })
    }

    pub fn command(&self, executable: &Path, cwd: &Path) -> Command {
        let mut command = Command::new(executable);
        command.current_dir(cwd);
        self.configure_command(&mut command);
        command
    }

    fn configure_command(&self, command: &mut Command) {
        command
            .env("PATH", &self.path)
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("CODEX_SESSION_ID");
        for (&key, value) in &self.shell_variables {
            if std::env::var_os(key).is_none() {
                command.env(key, value);
            }
        }
    }
}

fn validated_executable(path: &Path) -> Option<PathBuf> {
    which::which_in_global(path, None::<&OsStr>)
        .ok()?
        .find(|candidate| candidate == path && supported_executable(candidate))
}

fn supported_executable(path: &Path) -> bool {
    #[cfg(windows)]
    {
        !path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
            })
            && path.is_file()
    }
    #[cfg(not(windows))]
    {
        path.is_file()
    }
}
