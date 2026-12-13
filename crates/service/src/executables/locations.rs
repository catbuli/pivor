use super::ExecutableEnvironment;
use crate::adapters::{self, DirectoryRule};
use pivor_core::{CliId, LocationSource, McpLocations, TargetReviewReason};
use std::path::{Path, PathBuf};

pub(crate) struct CliDirectories {
    pub execution: Option<PathBuf>,
    pub target: PathBuf,
    pub target_variable: &'static str,
    execution_source: LocationSource,
    target_source: LocationSource,
    isolated: bool,
    comparable: bool,
}

impl ExecutableEnvironment {
    pub(crate) fn directories(&self, id: CliId) -> CliDirectories {
        let isolated = self.isolated_home.is_some();
        let home = self.home.as_deref().unwrap_or(Path::new(""));
        let client_home = self.isolated_home.as_deref().unwrap_or(home);
        let mut directories = CliDirectories {
            execution: None,
            target: client_home.to_owned(),
            target_variable: if isolated {
                "PIVOR_CLIENT_HOME"
            } else {
                "HOME"
            },
            execution_source: LocationSource::Native,
            target_source: if isolated {
                LocationSource::Isolated
            } else {
                LocationSource::Default
            },
            isolated,
            comparable: false,
        };
        let rule = adapters::directory_rule(id);
        let Some(variable) = rule.variable() else {
            return directories;
        };
        let service = self.service_variables.get(variable).map(PathBuf::from);
        match rule {
            DirectoryRule::Native(_) => {
                if let Some(path) = service {
                    directories.execution = Some(path);
                    directories.execution_source = LocationSource::ServiceEnv;
                }
            }
            DirectoryRule::Profile(_, directory) | DirectoryRule::Managed(_, directory) => {
                directories.comparable = true;
                let managed = matches!(rule, DirectoryRule::Managed(..));
                directories.target = client_home.join(directory);
                if !isolated
                    && let Some(path) =
                        service.filter(|path| !managed || !path.as_os_str().is_empty())
                {
                    directories.target = path;
                    directories.target_variable = variable;
                    directories.target_source = LocationSource::ServiceEnv;
                }
                let (root, source) = if managed {
                    (directories.target.clone(), directories.target_source)
                } else if let Some(path) = self.service_variables.get(variable) {
                    (PathBuf::from(path), LocationSource::ServiceEnv)
                } else if let Some(path) = self.shell_variables.get(variable) {
                    (PathBuf::from(path), LocationSource::LoginShell)
                } else {
                    (home.join(directory), LocationSource::Default)
                };
                directories.execution = Some(root);
                directories.execution_source = source;
            }
        }
        directories
    }
}

pub(crate) fn representable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|value| !value.chars().any(char::is_control))
}

fn same_directory(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(left), Ok(right)) if left == right)
}

impl CliDirectories {
    pub fn locations(&self) -> McpLocations {
        let mut locations = McpLocations {
            execution_root: None,
            execution_source: self.execution_source,
            target_source: self.target_source,
            review_reason: None,
        };
        if self.isolated && self.execution_source != LocationSource::Isolated {
            locations.execution_source = LocationSource::Native;
            return locations;
        }
        if let Some(root) = &self.execution {
            if representable(root) {
                locations.execution_root = root.to_str().map(str::to_owned);
            } else {
                locations.execution_source = LocationSource::Invalid;
            }
            if !self.isolated {
                locations.review_reason = if locations.execution_root.is_none() || !self.comparable
                {
                    Some(TargetReviewReason::CustomUnverified)
                } else if !same_directory(root, &self.target) {
                    Some(TargetReviewReason::DifferentRoots)
                } else {
                    None
                };
            }
        }
        locations
    }
}
