use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{ffi::OsStr, time::Duration};

#[cfg(unix)]
const SHELL_VARIABLES: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "NODE_EXTRA_CA_CERTS",
    "CODEX_HOME",
    "DSH_HOME",
    "HERMES_HOME",
];

#[derive(Default)]
pub(super) struct ShellEnvironment {
    pub(super) path: OsString,
    pub(super) variables: HashMap<&'static str, OsString>,
}

pub(super) fn common_bin_directories(home: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = home {
        paths.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
    }
    #[cfg(unix)]
    paths.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    #[cfg(target_os = "macos")]
    paths.push(PathBuf::from("/opt/homebrew/bin"));

    let mut supplemental = Vec::new();
    if let Some(home) = home {
        supplemental.extend(
            [
                ".volta/bin",
                ".mise/shims",
                ".local/share/mise/shims",
                ".asdf/shims",
                ".bun/bin",
            ]
            .map(|path| home.join(path)),
        );
        #[cfg(unix)]
        supplemental.extend(
            [
                ".local/share/pnpm",
                ".npm-global/bin",
                ".fnm/current/bin",
                ".nvm/current/bin",
            ]
            .map(|path| home.join(path)),
        );
        #[cfg(target_os = "macos")]
        supplemental.extend(
            [
                "Library/pnpm",
                "Library/Application Support/fnm/current/bin",
            ]
            .map(|path| home.join(path)),
        );
    }
    #[cfg(unix)]
    supplemental.push(PathBuf::from("/usr/local/sbin"));
    #[cfg(target_os = "macos")]
    supplemental.push(PathBuf::from("/opt/homebrew/sbin"));
    paths.extend(supplemental.into_iter().filter(|path| path.is_dir()));
    #[cfg(unix)]
    paths.extend(home.and_then(latest_nvm_bin_directory));
    paths
}

#[cfg(unix)]
fn latest_nvm_bin_directory(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home.join(".nvm/versions/node"))
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let version = node_version(entry.file_name().to_str()?)?;
            let bin = entry.path().join("bin");
            bin.is_dir().then_some((version, bin))
        })
        .max_by_key(|(version, _)| *version)
        .map(|(_, bin)| bin)
}

#[cfg(unix)]
fn node_version(name: &str) -> Option<(u64, u64, u64)> {
    let (major, rest) = name.strip_prefix('v')?.split_once('.')?;
    let (minor, patch) = rest.split_once('.')?;
    Some((
        major.parse().ok()?,
        minor.parse().ok()?,
        patch.parse().ok()?,
    ))
}

#[cfg(unix)]
pub(super) async fn user_shell_environment(
    shell: Option<&Path>,
    home: Option<&Path>,
) -> Option<ShellEnvironment> {
    let shell = shell?;
    match shell.file_name().and_then(OsStr::to_str) {
        Some("zsh" | "bash" | "sh" | "dash" | "ash" | "ksh" | "ksh93" | "mksh" | "yash") => {
            posix_shell_environment(shell, home).await
        }
        Some("fish") => probe_shell_environment(shell, home, &["-l", "-c"], Duration::from_secs(3))
            .await
            .inspect_err(|reason| log_shell_probe_warning("fish -l -c", reason))
            .ok(),
        _ => {
            log_shell_probe_warning(
                "Unsupported shell",
                "Using the service environment and standard directories",
            );
            None
        }
    }
}

#[cfg(unix)]
async fn posix_shell_environment(shell: &Path, home: Option<&Path>) -> Option<ShellEnvironment> {
    let login =
        match probe_shell_environment(shell, home, &["-l", "-c"], Duration::from_secs(2)).await {
            Ok(environment) if has_non_system_path(&environment.path) => return Some(environment),
            Ok(environment) => {
                log_shell_probe_warning(
                    "-l -c",
                    "PATH contains only system directories. Trying an interactive login shell",
                );
                Some(environment)
            }
            Err(reason) => {
                log_shell_probe_warning("-l -c", reason);
                None
            }
        };
    match probe_shell_environment(shell, home, &["-i", "-l", "-c"], Duration::from_secs(3)).await {
        Ok(environment) => Some(environment),
        Err(reason) => {
            log_shell_probe_warning("-i -l -c", reason);
            login
        }
    }
}

#[cfg(unix)]
fn has_non_system_path(path: &OsStr) -> bool {
    let system_directories = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(Path::new);
    std::env::split_paths(path)
        .any(|path| path.is_absolute() && !system_directories.contains(&path.as_path()))
}

#[cfg(unix)]
fn log_shell_probe_warning(mode: &str, reason: &str) {
    crate::service_log::record(
        pivor_core::ServiceLogLevel::Warn,
        "service/executables",
        "Falling back during user shell environment detection",
        Some(format!("{mode} | {reason}")),
    );
}

#[cfg(unix)]
pub(super) fn login_shell() -> Option<PathBuf> {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    let status = unsafe {
        libc::getpwuid_r(
            libc::geteuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut result,
        )
    };
    if status != 0 || result.is_null() {
        return None;
    }
    use std::os::unix::ffi::OsStrExt;
    let entry = unsafe { entry.assume_init() };
    if entry.pw_shell.is_null() {
        return None;
    }
    let shell = unsafe { std::ffi::CStr::from_ptr(entry.pw_shell) };
    let path = PathBuf::from(OsStr::from_bytes(shell.to_bytes()));
    path.is_absolute().then_some(path)
}

#[cfg(unix)]
pub(super) async fn probe_shell_environment(
    shell: &Path,
    home: Option<&Path>,
    args: &[&str],
    timeout: Duration,
) -> Result<ShellEnvironment, &'static str> {
    use crate::process::{ManagedChild, collect_output};
    use std::{io::ErrorKind, process::Stdio};

    let marker = format!("pivor-{}", uuid::Uuid::new_v4().simple());
    let script = format!(
        "/usr/bin/printf '\\0%s\\0' '{marker}-start'; /usr/bin/env -0; /usr/bin/printf '\\0%s\\0' '{marker}-end'"
    );
    let mut command = tokio::process::Command::new(shell);
    command
        .args(args)
        .arg(script)
        .env("PIVOR_RESOLVING_ENVIRONMENT", "1");
    if let Some(home) = home {
        command.current_dir(home);
    }
    let process = ManagedChild::spawn_without_terminal(command, Stdio::null())
        .map_err(|_| "Could not start the shell")?;
    let output = collect_output(process, 256 * 1024, Some(timeout))
        .await
        .map_err(|error| match error.kind() {
            ErrorKind::TimedOut => "Shell detection timed out",
            ErrorKind::InvalidData => "Shell output exceeds the limit",
            _ => "Could not collect shell output",
        })?;
    if !output.status.success() {
        return Err("Shell exited unsuccessfully");
    }
    parse_shell_environment(&output.stdout, &marker).ok_or("Shell returned no valid PATH")
}

#[cfg(unix)]
pub(super) fn parse_shell_environment(bytes: &[u8], marker: &str) -> Option<ShellEnvironment> {
    use std::os::unix::ffi::OsStringExt;
    let start = format!("{marker}-start");
    let end = format!("{marker}-end");
    let mut fields = bytes.split(|byte| *byte == 0);
    fields.find(|field| *field == start.as_bytes())?;
    let mut path = None;
    let mut variables = HashMap::new();
    for field in fields {
        if field == end.as_bytes() {
            return Some(ShellEnvironment {
                path: path?,
                variables,
            });
        }
        let Some(separator) = field.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        let key = &field[..separator];
        let value = &field[separator + 1..];
        if key == b"PATH" {
            path = Some(OsString::from_vec(value.to_vec()));
        } else if let Some(&key) = SHELL_VARIABLES
            .iter()
            .find(|key_name| key_name.as_bytes() == key)
        {
            variables.insert(key, OsString::from_vec(value.to_vec()));
        }
    }
    None
}
