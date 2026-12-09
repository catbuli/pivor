use futures_util::StreamExt;
use pivor_core::{ApiError, UpdateCheckResult};
use reqwest::Url;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
    time::Duration,
};

const DEFAULT_RELEASE_REPO: &str = "catbuli/pivor";

#[derive(Clone, Copy)]
pub enum UpdateTarget {
    Desktop,
    Cli,
}

#[derive(Deserialize)]
struct ReleaseManifest {
    version: String,
    tag: String,
    published_at: String,
    release_url: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    platforms: HashMap<String, UpdaterPlatformAsset>,
    assets: HashMap<String, PlatformAssets>,
}

#[derive(Deserialize)]
struct UpdaterPlatformAsset {
    url: String,
    signature: String,
}

#[derive(Deserialize)]
struct PlatformAssets {
    dmg: Option<ReleaseAsset>,
    cli: Option<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    url: String,
    sha256: String,
}

pub async fn check_for_updates(
    current_version: &str,
    manifest_url: Option<&str>,
    target: UpdateTarget,
) -> Result<UpdateCheckResult, ApiError> {
    let manifest_url = update_manifest_url(manifest_url)?;
    check_manifest(current_version, manifest_url, &current_platform(), target).await
}

pub fn update_manifest_url(explicit: Option<&str>) -> Result<Option<Url>, ApiError> {
    resolve_manifest_url(
        explicit,
        &[
            env::var("PIVOR_UPDATE_MANIFEST_URL").ok().as_deref(),
            option_env!("PIVOR_UPDATE_MANIFEST_URL"),
        ],
        &[
            env::var("PIVOR_RELEASE_REPO").ok().as_deref(),
            option_env!("PIVOR_RELEASE_REPO"),
            Some(DEFAULT_RELEASE_REPO),
        ],
    )
}

fn current_platform() -> String {
    let platform = if env::consts::OS == "macos" {
        "darwin"
    } else {
        env::consts::OS
    };
    format!("{platform}-{}", env::consts::ARCH)
}

fn resolve_manifest_url(
    explicit: Option<&str>,
    manifest_urls: &[Option<&str>],
    repositories: &[Option<&str>],
) -> Result<Option<Url>, ApiError> {
    if let Some(url) = explicit.or_else(|| configured_value(manifest_urls)) {
        return parse_manifest_url(url).map(Some);
    }
    let Some(repo) = configured_value(repositories) else {
        return Ok(None);
    };
    if !valid_repository(repo) {
        return Err(ApiError::new(
            "invalid_release_repo",
            "The release repository must use the owner/repo format",
        ));
    }
    parse_manifest_url(&format!(
        "https://github.com/{repo}/releases/latest/download/latest.json"
    ))
    .map(Some)
}

fn configured_value<'a>(values: &[Option<&'a str>]) -> Option<&'a str> {
    values
        .iter()
        .copied()
        .flatten()
        .find(|value| !value.is_empty())
}

fn valid_repository(repo: &str) -> bool {
    repo.split_once('/').is_some_and(|(owner, name)| {
        !owner.is_empty()
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !matches!(name, "" | "." | "..")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    })
}

fn parse_manifest_url(value: &str) -> Result<Url, ApiError> {
    validate_update_url(value, true)
}

pub fn is_local_update_url(url: &Url) -> bool {
    url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
}

pub fn validate_update_url(value: &str, allow_local_http: bool) -> Result<Url, ApiError> {
    Url::parse(value)
        .ok()
        .filter(|url| {
            (url.scheme() == "https" || (allow_local_http && is_local_update_url(url)))
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
        .ok_or_else(|| {
            ApiError::new(
                "invalid_manifest_url",
                "Use HTTPS without credentials. Local HTTP is only allowed for localhost or 127.0.0.1 testing",
            )
        })
}

async fn check_manifest(
    current_version: &str,
    manifest_url: Option<Url>,
    platform: &str,
    target: UpdateTarget,
) -> Result<UpdateCheckResult, ApiError> {
    let Some(url) = manifest_url else {
        return Ok(UpdateCheckResult {
            current_version: current_version.into(),
            configured: false,
            latest_version: None,
            update_available: false,
            notes: None,
            updater_available: false,
            tag: None,
            published_at: None,
            release_url: None,
            download_url: None,
            sha256: None,
            detail: "No release repository is configured".into(),
        });
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .referer(false)
        .https_only(url.scheme() == "https")
        .redirect(update_redirect_policy(is_local_update_url(&url)))
        .no_proxy()
        .build()
        .map_err(|_| {
            ApiError::new(
                "update_client_error",
                "Could not initialize the update check",
            )
        })?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(manifest_network_error)?;
    if !response.status().is_success() {
        return Err(ApiError::new(
            "manifest_http_error",
            format!(
                "Release manifest request failed (HTTP {})",
                response.status().as_u16()
            ),
        ));
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(manifest_network_error)?;
        if body.len() + chunk.len() > 1024 * 1024 {
            return Err(ApiError::new(
                "invalid_manifest",
                "The release manifest is too large",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    parse_manifest(&body, current_version, platform, target)
}

fn manifest_network_error(error: reqwest::Error) -> ApiError {
    let message = if error.is_timeout() {
        "Timed out reading the release manifest. Try again"
    } else {
        "Could not read the release manifest. Check your connection and the update URL"
    };
    ApiError::new("manifest_network_error", message)
}

fn parse_manifest(
    body: &[u8],
    current_version: &str,
    platform: &str,
    target: UpdateTarget,
) -> Result<UpdateCheckResult, ApiError> {
    let mut manifest: ReleaseManifest = serde_json::from_slice(body).map_err(|_| {
        ApiError::new(
            "invalid_manifest",
            "The release manifest contains invalid JSON or fields",
        )
    })?;
    let current = Version::parse(current_version)
        .map_err(|_| ApiError::new("invalid_current_version", "The client version is invalid"))?;
    let latest = Version::parse(&manifest.version).map_err(|_| {
        ApiError::new(
            "invalid_manifest",
            "The release manifest contains an invalid version",
        )
    })?;
    let update_available = latest.cmp_precedence(&current).is_gt();
    if manifest.tag.strip_prefix('v').unwrap_or(&manifest.tag) != manifest.version {
        return Err(ApiError::new(
            "invalid_manifest",
            "The release tag does not match its version",
        ));
    }
    let updater_available = matches!(target, UpdateTarget::Desktop)
        && manifest
            .platforms
            .get(platform)
            .or_else(|| {
                matches!(platform, "darwin-aarch64" | "darwin-x86_64")
                    .then(|| manifest.platforms.get("darwin-universal"))
                    .flatten()
            })
            .is_some_and(|asset| {
                validate_update_url(&asset.url, true).is_ok() && !asset.signature.trim().is_empty()
            });
    let notes = manifest
        .notes
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let exact = manifest.assets.remove(platform);
    let asset = match target {
        UpdateTarget::Desktop => exact.and_then(|assets| assets.dmg).or_else(|| {
            if matches!(platform, "darwin-aarch64" | "darwin-x86_64") {
                manifest.assets.remove("darwin-universal")?.dmg
            } else {
                None
            }
        }),
        UpdateTarget::Cli => exact.and_then(|assets| assets.cli),
    };
    let (download_url, sha256) = asset
        .map(|asset| (Some(asset.url), Some(asset.sha256)))
        .unwrap_or_default();
    let detail = if update_available {
        if updater_available || download_url.is_some() {
            "New version available"
        } else {
            "A new version is available. The release manifest lists no installer for this platform"
        }
    } else {
        "You are using the latest version"
    };
    Ok(UpdateCheckResult {
        current_version: current_version.into(),
        configured: true,
        latest_version: Some(manifest.version),
        update_available,
        notes,
        updater_available,
        tag: Some(manifest.tag),
        published_at: Some(manifest.published_at),
        release_url: Some(manifest.release_url),
        download_url,
        sha256,
        detail: detail.into(),
    })
}

fn update_redirect_policy(allow_local_http: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10
            || validate_update_url(attempt.url().as_str(), allow_local_http).is_err()
        {
            attempt.error("Unsafe update redirect")
        } else {
            attempt.follow()
        }
    })
}

fn update_io_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        "update_io_error",
        format!("Could not replace the CLI: {error}"),
    )
}

fn standalone_executable(executable: &Path) -> Result<PathBuf, ApiError> {
    let executable = executable.canonicalize().map_err(update_io_error)?;
    let components: Vec<_> = executable.components().collect();
    if components.windows(3).any(|parts| {
        parts[0]
            .as_os_str()
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".app")
            && parts[1].as_os_str() == "Contents"
            && parts[2].as_os_str() == "MacOS"
    }) {
        return Err(ApiError::new(
            "app_bundle_update_required",
            "This CLI belongs to a signed .app bundle. Use Download and install in Pivor desktop settings to update the app and its CLI together",
        ));
    }
    Ok(executable)
}

pub async fn apply_cli_update(
    current_version: &str,
    manifest_url: Option<&str>,
) -> Result<UpdateCheckResult, ApiError> {
    let executable = env::current_exe().map_err(update_io_error)?;
    apply_cli_update_at(
        current_version,
        update_manifest_url(manifest_url)?,
        &executable,
    )
    .await
}

async fn apply_cli_update_at(
    current_version: &str,
    manifest_url: Option<Url>,
    executable: &Path,
) -> Result<UpdateCheckResult, ApiError> {
    let executable = standalone_executable(executable)?;
    let allow_local_http = manifest_url.as_ref().is_some_and(is_local_update_url);
    let result = check_manifest(
        current_version,
        manifest_url,
        &current_platform(),
        UpdateTarget::Cli,
    )
    .await?;
    if !result.update_available {
        return Ok(result);
    }
    let url = result.download_url.as_deref().ok_or_else(|| {
        ApiError::new(
            "cli_update_unavailable",
            "The release has no CLI archive for this platform",
        )
    })?;
    let url = validate_update_url(url, allow_local_http)?;
    if !url.path().ends_with(".tar.gz") {
        return Err(ApiError::new(
            "invalid_cli_archive",
            "The CLI download must be a .tar.gz archive",
        ));
    }
    let expected = result
        .sha256
        .as_deref()
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            ApiError::new(
                "invalid_checksum",
                "The CLI archive requires a 64-character SHA-256 checksum",
            )
        })?;
    let parent = executable
        .parent()
        .ok_or_else(|| update_io_error("Missing executable directory"))?;
    let staging = tempfile::Builder::new()
        .prefix(".pivor-update-")
        .tempdir_in(parent)
        .map_err(update_io_error)?;
    let archive_path = staging.path().join("update.tar.gz");
    let mut archive = tokio::fs::File::create(&archive_path)
        .await
        .map_err(update_io_error)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .https_only(!allow_local_http)
        .redirect(update_redirect_policy(allow_local_http))
        .no_proxy()
        .build()
        .map_err(update_io_error)?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| ApiError::new("update_download_failed", error.to_string()))?;
    if !response.status().is_success() {
        return Err(ApiError::new(
            "update_download_failed",
            format!("CLI download failed (HTTP {})", response.status().as_u16()),
        ));
    }
    let mut stream = response.bytes_stream();
    let mut hash = Sha256::new();
    let mut size = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|error| ApiError::new("update_download_failed", error.to_string()))?;
        size += chunk.len() as u64;
        if size > 256 * 1024 * 1024 {
            return Err(ApiError::new(
                "invalid_cli_archive",
                "The CLI archive exceeds 256 MiB",
            ));
        }
        hash.update(&chunk);
        tokio::io::AsyncWriteExt::write_all(&mut archive, &chunk)
            .await
            .map_err(update_io_error)?;
    }
    archive.sync_all().await.map_err(update_io_error)?;
    drop(archive);
    if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected) {
        return Err(ApiError::new(
            "checksum_mismatch",
            "SHA-256 verification failed. The installed CLI was not changed",
        ));
    }
    let destination = executable.clone();
    tokio::task::spawn_blocking(move || {
        replace_cli_archive(&archive_path, &destination, staging.path())
    })
    .await
    .map_err(update_io_error)??;
    Ok(result)
}

fn replace_cli_archive(
    archive_path: &Path,
    executable: &Path,
    staging: &Path,
) -> Result<(), ApiError> {
    let mut decoder =
        flate2::read::GzDecoder::new(fs::File::open(archive_path).map_err(update_io_error)?);
    let replacement = staging.join("pivor-new");
    let invalid_archive = || {
        ApiError::new(
            "invalid_cli_archive",
            "The archive must contain exactly one regular pivor executable at its root",
        )
    };
    let mut found = false;
    {
        let mut archive = tar::Archive::new(&mut decoder);
        for entry in archive.entries().map_err(|_| invalid_archive())? {
            let mut entry = entry.map_err(|_| invalid_archive())?;
            let path = entry.path().map_err(|_| invalid_archive())?;
            let components: Vec<_> = path
                .components()
                .filter(|part| !matches!(part, Component::CurDir))
                .collect();
            if components.is_empty() && entry.header().entry_type().is_dir() {
                continue;
            }
            let name = if cfg!(windows) { "pivor.exe" } else { "pivor" };
            if found
                || components != [Component::Normal(name.as_ref())]
                || !entry.header().entry_type().is_file()
                || entry.size() == 0
                || entry.size() > 256 * 1024 * 1024
            {
                return Err(invalid_archive());
            }
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&replacement)
                .map_err(update_io_error)?;
            let copied = std::io::copy(&mut entry, &mut output).map_err(|_| invalid_archive())?;
            if copied != entry.size() {
                return Err(invalid_archive());
            }
            output
                .set_permissions(
                    fs::metadata(executable)
                        .map_err(update_io_error)?
                        .permissions(),
                )
                .map_err(update_io_error)?;
            output.sync_all().map_err(update_io_error)?;
            found = true;
        }
    }
    let mut remainder = Vec::new();
    decoder
        .by_ref()
        .take(1024 * 1024)
        .read_to_end(&mut remainder)
        .map_err(|_| invalid_archive())?;
    if !found || remainder.iter().any(|byte| *byte != 0) || remainder.len() >= 1024 * 1024 {
        return Err(invalid_archive());
    }
    let backup = executable.with_extension("backup");
    let backup_staging = staging.join("pivor-backup");
    fs::copy(executable, &backup_staging).map_err(update_io_error)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&backup_staging)
        .map_err(update_io_error)?
        .sync_all()
        .map_err(update_io_error)?;
    fs::rename(&backup_staging, &backup).map_err(update_io_error)?;
    #[cfg(windows)]
    {
        let previous = staging.join("pivor-running.exe");
        fs::rename(executable, &previous).map_err(update_io_error)?;
        if let Err(error) = fs::rename(&replacement, executable) {
            fs::rename(&previous, executable).map_err(update_io_error)?;
            return Err(update_io_error(error));
        }
    }
    #[cfg(not(windows))]
    fs::rename(&replacement, executable).map_err(update_io_error)?;
    Ok(())
}

#[cfg(test)]
mod tests;
