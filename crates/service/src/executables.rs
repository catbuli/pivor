use crate::adapters;
use pivor_core::{
    ApiError, CliId, DiscoverySource, ExecutableCandidate, ExecutableCandidates,
    ExecutableDiscoveryMode,
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tokio::{process::Command, sync::Mutex};

mod environment;
pub(crate) mod locations;
mod probe;
#[cfg(test)]
mod tests;

#[cfg(not(unix))]
use environment::ShellEnvironment;
use environment::common_bin_directories;
#[cfg(unix)]
use environment::{login_shell, user_shell_environment};
use probe::SharedStartupCheck;
pub(crate) use probe::{StartupCheck, cli_exit_error};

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
    pub(crate) home: Option<PathBuf>,
    pub(crate) isolated_home: Option<PathBuf>,
    service_variables: HashMap<&'static str, OsString>,
    sources: HashMap<PathBuf, DiscoverySource>,
    startup_checks: Mutex<HashMap<(CliId, PathBuf), SharedStartupCheck>>,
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
        let paths = std::env::split_paths(&shell.path)
            .map(|path| (path, DiscoverySource::ShellPath))
            .chain(
                self.inherited_path
                    .iter()
                    .flat_map(std::env::split_paths)
                    .map(|path| (path, DiscoverySource::ServicePath)),
            )
            .chain(
                common_bin_directories(self.home.as_deref())
                    .into_iter()
                    .map(|path| (path, DiscoverySource::CommonDir)),
            );
        let mut environment = ExecutableEnvironment::from_sources(paths, self.home.clone());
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
    #[cfg(test)]
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self::from_sources(
            paths
                .into_iter()
                .map(|path| (path, DiscoverySource::ServicePath)),
            directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned()),
        )
    }

    fn from_sources(
        paths: impl IntoIterator<Item = (PathBuf, DiscoverySource)>,
        home: Option<PathBuf>,
    ) -> Self {
        let mut unique = Vec::new();
        let mut sources = HashMap::new();
        for (path, source) in paths {
            if path.is_absolute()
                && !sources.contains_key(&path)
                && std::env::join_paths([&path]).is_ok()
            {
                sources.insert(path.clone(), source);
                unique.push(path);
            }
        }
        Self {
            path: std::env::join_paths(unique).unwrap_or_default(),
            home,
            isolated_home: std::env::var_os("PIVOR_CLIENT_HOME").map(PathBuf::from),
            service_variables: CliId::ALL
                .into_iter()
                .filter_map(|id| adapters::directory_rule(id).variable())
                .chain(environment::SHELL_VARIABLES.iter().copied())
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value)))
                .collect(),
            sources,
            shell_variables: HashMap::new(),
            startup_checks: Mutex::new(HashMap::new()),
        }
    }

    pub fn resolve(&self, id: CliId, executable: &str) -> Option<PathBuf> {
        let candidates = if executable == id.executable() {
            adapters::executable_candidates(id, self.home.as_deref())
        } else {
            Vec::new()
        };
        self.resolve_with_candidates(id, executable, &candidates)
    }

    fn resolve_with_candidates(
        &self,
        id: CliId,
        executable: &str,
        candidates: &[PathBuf],
    ) -> Option<PathBuf> {
        self.find_candidates(id, executable, candidates)
            .into_iter()
            .next()
            .map(|(path, _)| path)
    }

    fn find_candidates(
        &self,
        id: CliId,
        executable: &str,
        candidates: &[PathBuf],
    ) -> Vec<(PathBuf, DiscoverySource)> {
        let requested = Path::new(executable);
        if requested.is_absolute() {
            return validated_executable(requested)
                .map(|path| (path, DiscoverySource::ExplicitPath))
                .into_iter()
                .collect();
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
            .map(|path| {
                let source = path
                    .parent()
                    .and_then(|parent| self.sources.get(parent))
                    .copied()
                    .unwrap_or(DiscoverySource::ServicePath);
                (path, source)
            })
            .collect::<Vec<_>>();
        paths.extend(
            candidates
                .iter()
                .filter_map(|path| validated_executable(path))
                .map(|path| (path, DiscoverySource::Platform)),
        );
        let mut seen = std::collections::HashSet::new();
        paths.retain(|(path, _)| seen.insert(path.clone()));
        if executable == id.executable() {
            paths.sort_by_cached_key(|(path, _)| adapters::bundled_app(id, path).is_some());
        }
        paths
    }

    pub async fn discover(
        self: &Arc<Self>,
        id: CliId,
        executable: &str,
        mode: ExecutableDiscoveryMode,
    ) -> Result<ExecutableCandidates, ApiError> {
        let platform_candidates =
            if mode == ExecutableDiscoveryMode::Check && executable != id.executable() {
                Vec::new()
            } else {
                adapters::executable_candidates(id, self.home.as_deref())
            };
        self.discover_with_candidates(id, executable, mode, &platform_candidates)
            .await
    }

    async fn discover_with_candidates(
        self: &Arc<Self>,
        id: CliId,
        executable: &str,
        mode: ExecutableDiscoveryMode,
        platform_candidates: &[PathBuf],
    ) -> Result<ExecutableCandidates, ApiError> {
        let mut paths = self.find_candidates(
            id,
            executable,
            if executable == id.executable() {
                platform_candidates
            } else {
                &[]
            },
        );
        let resolved_path = paths.first().map(|(path, _)| path.clone());
        let preferred_path = if mode == ExecutableDiscoveryMode::Check {
            paths.truncate(1);
            resolved_path
                .clone()
                .filter(|_| executable == id.executable())
        } else if executable == id.executable() {
            resolved_path.clone()
        } else {
            let mut defaults = self.find_candidates(id, id.executable(), platform_candidates);
            let preferred_path = defaults.first().map(|(path, _)| path.clone());
            if mode == ExecutableDiscoveryMode::List {
                std::mem::swap(&mut paths, &mut defaults);
            }
            for path in defaults {
                if !paths.iter().any(|(existing, _)| *existing == path.0) {
                    paths.push(path);
                }
            }
            preferred_path
        };
        let truncated = paths.len() > MAX_CANDIDATES;
        if truncated
            && let Some(current) = &resolved_path
            && let Some(index) = paths.iter().position(|(path, _)| path == current)
            && index >= MAX_CANDIDATES
        {
            paths.swap(MAX_CANDIDATES - 1, index);
        }
        paths.truncate(MAX_CANDIDATES);
        let mut results = vec![Ok(StartupCheck::Checking); paths.len()];
        if mode != ExecutableDiscoveryMode::List {
            let mut pending = paths.iter().enumerate();
            let mut checks = tokio::task::JoinSet::new();
            loop {
                while checks.len() < CONCURRENT_CANDIDATE_CHECKS {
                    let Some((index, (path, _))) = pending.next() else {
                        break;
                    };
                    let environment = self.clone();
                    let path = path.clone();
                    checks
                        .spawn(async move { (index, environment.check_startup(id, &path).await) });
                }
                let Some(result) = checks.join_next().await else {
                    break;
                };
                let (index, check) = result.map_err(crate::internal)?;
                results[index] = check;
            }
        }
        let candidates = paths
            .into_iter()
            .zip(results)
            .map(|((path, discovered_via), check)| ExecutableCandidate {
                path: path.to_string_lossy().into_owned(),
                discovered_via: Some(discovered_via),
                bundled_app: adapters::bundled_app(id, &path).map(str::to_owned),
                startup_checking: matches!(check, Ok(StartupCheck::Checking)),
                startup_verified: matches!(check, Ok(StartupCheck::Verified(_))),
                startup_timeout_secs: check.as_ref().ok().and_then(StartupCheck::timeout_secs),
                version: match &check {
                    Ok(StartupCheck::Verified(version)) => version.clone(),
                    _ => None,
                },
                detail: match check {
                    Ok(result) => result.detail(),
                    Err(reason) => reason,
                },
            })
            .collect();
        Ok(ExecutableCandidates {
            resolved_path: resolved_path.map(|path| path.to_string_lossy().into_owned()),
            preferred_path: preferred_path.map(|path| path.to_string_lossy().into_owned()),
            candidates,
            truncated,
        })
    }

    pub fn command(&self, id: CliId, executable: &Path, cwd: &Path) -> Command {
        let mut command = adapters::build_command(id, executable);
        command.current_dir(cwd);
        self.configure_command(&mut command);
        if let adapters::DirectoryRule::Managed(name, _) = adapters::directory_rule(id)
            && let Some(root) = self.directories(id).execution
        {
            command.env(name, root);
        }
        command
    }

    fn configure_command(&self, command: &mut Command) {
        command
            .env("PATH", &self.path)
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("CODEX_SESSION_ID");
        command
            .envs(&self.shell_variables)
            .envs(&self.service_variables);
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
