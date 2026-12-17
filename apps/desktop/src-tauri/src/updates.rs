use pivor_core::{
    ApiError, DownloadUpdateRequest, InstallUpdateRequest, ServiceStopSnapshot,
    UpdateInstallProgress, UpdateInstallStage,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tauri::{Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Default)]
pub struct UpdateState {
    pending: tokio::sync::Mutex<Option<(Update, Arc<[u8]>)>>,
}

pub fn update_pubkey() -> Option<String> {
    std::env::var("PIVOR_UPDATE_PUBKEY")
        .ok()
        .or_else(|| option_env!("PIVOR_UPDATE_PUBKEY").map(str::to_owned))
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
}

pub fn configure(config: &mut tauri::Config) {
    let local = pivor_client::updates::update_manifest_url(None)
        .ok()
        .flatten()
        .as_ref()
        .is_some_and(pivor_client::updates::is_local_update_url);
    let updater = config
        .plugins
        .0
        .entry("updater".into())
        .or_insert_with(|| serde_json::json!({}));
    updater["dangerousInsecureTransportProtocol"] = local.into();
    if let Some(key) = update_pubkey() {
        updater["pubkey"] = key.into();
    }
}

fn progress(
    app: &tauri::AppHandle,
    stage: UpdateInstallStage,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
) {
    let _ = app.emit(
        "pivor://update-progress",
        UpdateInstallProgress {
            stage,
            downloaded_bytes,
            total_bytes,
        },
    );
}

fn updater_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new("update_install_failed", error.to_string())
}

#[tauri::command]
pub async fn download_update(
    app: tauri::AppHandle,
    request: DownloadUpdateRequest,
) -> Result<(), ApiError> {
    let state = app.state::<UpdateState>();
    let mut pending = state
        .pending
        .try_lock()
        .map_err(|_| ApiError::new("update_in_progress", "An update is already in progress"))?;
    if pending
        .as_ref()
        .is_none_or(|(update, _)| update.version != request.version)
    {
        *pending = None;
        progress(&app, UpdateInstallStage::Checking, 0, None);
        let endpoint = pivor_client::updates::update_manifest_url(None)?.ok_or_else(|| {
            ApiError::new("update_unconfigured", "No update endpoint is configured")
        })?;
        let local = pivor_client::updates::is_local_update_url(&endpoint);
        let key = update_pubkey().ok_or_else(|| {
            ApiError::new(
                "update_pubkey_missing",
                "This build has no updater public key. Download a signed release manually",
            )
        })?;
        let mut builder = app
            .updater_builder()
            .pubkey(key)
            .timeout(Duration::from_secs(300))
            .configure_client(move |client| {
                client
                    .https_only(!local)
                    .redirect(tauri_plugin_updater_redirect(local))
            });
        if local {
            builder = builder.no_proxy();
        }
        let update = builder
            .endpoints(vec![endpoint])
            .map_err(updater_error)?
            .build()
            .map_err(updater_error)?
            .check()
            .await
            .map_err(updater_error)?
            .ok_or_else(|| {
                ApiError::new(
                    "update_unavailable",
                    "No newer application update is available",
                )
            })?;
        if update.version != request.version {
            return Err(ApiError::new(
                "update_version_changed",
                "The available version changed. Check for updates again",
            ));
        }
        pivor_client::updates::validate_update_url(update.download_url.as_str(), local)?;
        progress(&app, UpdateInstallStage::Downloading, 0, None);
        let downloaded = AtomicU64::new(0);
        let total_bytes = AtomicU64::new(0);
        let bytes = update
            .download(
                |chunk, total| {
                    let downloaded =
                        downloaded.fetch_add(chunk as u64, Ordering::Relaxed) + chunk as u64;
                    total_bytes.store(total.unwrap_or(0), Ordering::Relaxed);
                    progress(&app, UpdateInstallStage::Downloading, downloaded, total);
                },
                || {
                    progress(
                        &app,
                        UpdateInstallStage::Verifying,
                        downloaded.load(Ordering::Relaxed),
                        Some(total_bytes.load(Ordering::Relaxed)).filter(|total| *total > 0),
                    );
                },
            )
            .await
            .map_err(updater_error)?;
        *pending = Some((update, bytes.into()));
    }
    let size = pending.as_ref().map_or(0, |(_, bytes)| bytes.len() as u64);
    progress(&app, UpdateInstallStage::Ready, size, Some(size));
    Ok(())
}

#[tauri::command]
pub async fn get_update_stop_snapshot() -> Result<Option<ServiceStopSnapshot>, ApiError> {
    pivor_client::desktop_update_stop_snapshot(&pivor_client::default_data_dir()).await
}

#[tauri::command]
pub async fn install_update(
    app: tauri::AppHandle,
    request: InstallUpdateRequest,
) -> Result<(), ApiError> {
    let state = app.state::<UpdateState>();
    let pending = state
        .pending
        .try_lock()
        .map_err(|_| ApiError::new("update_in_progress", "An update is already in progress"))?;
    let (update, bytes) = pending.as_ref().ok_or_else(|| {
        ApiError::new(
            "update_not_downloaded",
            "Download and verify the update first",
        )
    })?;
    if update.version != request.version {
        return Err(ApiError::new(
            "update_version_changed",
            "The downloaded version does not match. Download the update again",
        ));
    }
    let update = update.clone();
    let bytes = Arc::clone(bytes);
    progress(&app, UpdateInstallStage::StoppingService, 0, None);
    let _operation = crate::runtime::service::stop_for_update(request.service.as_ref()).await?;
    progress(&app, UpdateInstallStage::Installing, 0, None);
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(updater_error)?
        .map_err(updater_error)?;
    progress(&app, UpdateInstallStage::Restarting, 0, None);
    app.restart();
}

fn tauri_plugin_updater_redirect(local: bool) -> reqwest_updater::redirect::Policy {
    reqwest_updater::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10
            || pivor_client::updates::validate_update_url(attempt.url().as_str(), local).is_err()
        {
            attempt.error("Unsafe update redirect")
        } else {
            attempt.follow()
        }
    })
}
