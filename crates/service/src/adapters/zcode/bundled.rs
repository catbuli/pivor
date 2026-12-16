use super::valid_model_id;
use crate::adapters::CliLoginError;
use pivor_core::{ApiError, CliAccountAuth, CliLoginResult};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;
use tokio::process::Command;

const ENTRY: &str = "ZCode.app/Contents/Resources/glm/zcode.cjs";
const PROVIDER_CONFIG: &str = "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE";

pub fn detect_app(path: &Path) -> Option<&'static str> {
    bundled_entry(path).map(|_| "ZCode")
}

pub fn account_auth(path: &Path) -> Option<CliAccountAuth> {
    detect_app(path).map(|_| CliAccountAuth::ZcodeCodingPlan)
}

fn bundled_entry(path: &Path) -> Option<PathBuf> {
    let entry = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    entry.ends_with(ENTRY).then_some(entry)
}

pub fn build_command(executable: &Path) -> Option<Command> {
    let entry = bundled_entry(executable)?;
    let resources = entry.parent()?.parent()?;
    let command = Command::new(executable);
    #[cfg(target_os = "macos")]
    let command = {
        let contents = resources.parent()?;
        match bundled_runtime(contents).filter(|_| resources.join("app.asar").is_file()) {
            Some(runtime) => {
                let mut command = Command::new(runtime);
                command
                    .env("ELECTRON_RUN_AS_NODE", "1")
                    .env("PIVOR_ZCODE_RESOURCES", resources)
                    .arg("--import")
                    .arg(bundled_keyring_preload())
                    .arg(&entry);
                command
            }
            None => command,
        }
    };
    let mut command = command;
    if std::env::var_os(PROVIDER_CONFIG).is_none() {
        let provider = resources.join("config/provider/zcode-builtin.json");
        if provider.is_file() {
            command.env(PROVIDER_CONFIG, provider);
        }
    }
    Some(command)
}

#[cfg(target_os = "macos")]
fn bundled_runtime(contents: &Path) -> Option<PathBuf> {
    [
        "Frameworks/ZCode Helper.app/Contents/MacOS/ZCode Helper",
        "MacOS/ZCode",
    ]
    .into_iter()
    .map(|relative| contents.join(relative))
    .find(|path| {
        which::which_in_global(path, None::<&std::ffi::OsStr>)
            .is_ok_and(|mut paths| paths.any(|candidate| candidate == *path))
    })
}

#[cfg(target_os = "macos")]
fn bundled_keyring_preload() -> String {
    use std::fmt::Write;
    let mut url = String::from("data:text/javascript,");
    for byte in include_bytes!("keyring-preload.mjs") {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(byte) {
            url.push(char::from(*byte));
        } else {
            write!(url, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    url
}

pub fn executable_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let applications = home
            .map(|home| home.join("Applications"))
            .into_iter()
            .chain(std::iter::once(PathBuf::from("/Applications")));
        applications.map(|path| path.join(ENTRY)).collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}

pub(crate) fn configure_logout(command: &mut Command) {
    command.args(["logout", "--json"]);
}

pub(crate) fn confirm_logout(output: &Output) -> bool {
    output.status.success()
        && serde_json::from_slice::<Value>(&output.stdout)
            .is_ok_and(|receipt| receipt["status"] == "logged_out")
}

pub(crate) enum LoginProvider {
    Bigmodel,
    Zai,
}

impl LoginProvider {
    pub(crate) fn parse(provider: Option<&str>) -> Result<Self, ApiError> {
        match provider {
            Some("bigmodel") => Ok(Self::Bigmodel),
            Some("zai") => Ok(Self::Zai),
            _ => Err(ApiError::new(
                "invalid_request",
                "Select BigModel or Z.AI for ZCode login",
            )),
        }
    }

    fn family(&self) -> &'static str {
        match self {
            Self::Bigmodel => "bigmodel",
            Self::Zai => "zai",
        }
    }

    pub(crate) fn configure_login(&self, command: &mut Command) {
        command.args(["login", self.family(), "--json"]);
    }

    pub(crate) fn login_result(&self, output: &Output) -> Result<CliLoginResult, CliLoginError> {
        if output.status.success() {
            return parse_login_receipt(&output.stdout, self.family());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("Authorization timed out") {
            return Err(CliLoginError::TimedOut);
        }
        if stderr
            .lines()
            .any(|line| line.trim() == "Error: Login succeeded but updating ZCode config failed.")
        {
            return Err(CliLoginError::ModelUpdateFailed);
        }
        Err(CliLoginError::Failed)
    }
}

pub(super) fn parse_login_receipt(
    stdout: &[u8],
    family: &str,
) -> Result<CliLoginResult, CliLoginError> {
    #[derive(Deserialize)]
    struct Receipt {
        status: String,
        provider: String,
        model: String,
    }
    let receipt: Receipt =
        serde_json::from_slice(stdout).map_err(|_| CliLoginError::InvalidResponse)?;
    let prefix = format!("account:{family}-individual-coding-plan/");
    let model = receipt
        .model
        .strip_prefix(&prefix)
        .ok_or(CliLoginError::InvalidResponse)?;
    if receipt.status != "ready" || receipt.provider != family || !valid_model_id(model, b"._-") {
        return Err(CliLoginError::InvalidResponse);
    }
    Ok(CliLoginResult {
        model: Some(model.into()),
    })
}
