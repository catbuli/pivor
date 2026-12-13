use crate::i18n::Locale;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_notification::NotificationExt;

pub(crate) mod notifications;
pub(crate) mod service;

mod tray;
use notifications::monitor;
use tray::{TrayState, TrayStatus};

#[derive(Default)]
pub struct DesktopState {
    navigation: Mutex<Option<DesktopNavigation>>,
    tray: Mutex<TrayState>,
}

impl DesktopState {
    fn locale(&self) -> Locale {
        self.tray
            .lock()
            .expect("Desktop tray state poisoned")
            .locale
    }
}

fn prompt_preview(locale: Locale, prompt_preview: &str, limit: usize) -> String {
    let normalized = prompt_preview
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return locale.text("notification.emptyPrompt").into();
    }
    let mut chars = normalized.chars();
    let mut body: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        body.pop();
        body.push('…');
    }
    body
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct DesktopNavigation {
    page: String,
    task_id: Option<String>,
    session_id: Option<String>,
}

pub(crate) fn navigate(app: &tauri::AppHandle, navigation: DesktopNavigation) {
    if let Ok(mut pending) = app.state::<DesktopState>().navigation.lock() {
        *pending = Some(navigation);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit("desktop-navigation", ());
}

fn tray_image() -> tauri::image::Image<'static> {
    let size = 44usize;
    let mut pixels = vec![0; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let mut sum = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) / size as f32 * 128.0;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) / size as f32 * 128.0;
                    let pillar =
                        (26.0..=50.0).contains(&x) && y >= 20.0 && y <= 96.0 + (x - 26.0) * 0.55;
                    let top_wing = (60.0..=104.0).contains(&x)
                        && y >= 20.0 + (x - 60.0) * 0.5
                        && y <= 46.0 + (x - 60.0) * 0.5;
                    let bottom_wing = (60.0..=104.0).contains(&x)
                        && (56.0..=104.0).contains(&y)
                        && (y - 80.0).abs() <= (104.0 - x) * 0.54;
                    let weight = if pillar {
                        1.0
                    } else if bottom_wing {
                        0.72
                    } else if top_wing {
                        0.42
                    } else {
                        0.0
                    };
                    sum += weight;
                }
            }
            let alpha = ((sum / 16.0) * 255.0).round().clamp(0.0, 255.0) as u8;
            if alpha > 0 {
                let offset = (py * size + px) * 4;
                pixels[offset..offset + 4].copy_from_slice(&[16, 185, 129, alpha]);
            }
        }
    }
    tauri::image::Image::new_owned(pixels, size as u32, size as u32)
}

pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    for window in app.webview_windows().values() {
        window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)))?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let handle = app.handle().clone();
        app.notification().on_action(move |action| {
            if action.action_id() == "dismiss" {
                return;
            }
            let navigation = action
                .notification()
                .and_then(|notification| notification.extra().get("navigation"))
                .and_then(|value| serde_json::from_value::<DesktopNavigation>(value.clone()).ok())
                .unwrap_or(DesktopNavigation {
                    page: "activity".into(),
                    task_id: None,
                    session_id: None,
                });
            navigate(&handle, navigation);
        })?;
    }
    tray::setup(app.handle())?;
    let session = pivor_client::desktop_session(&pivor_client::default_data_dir())?;
    app.manage(session);
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.manage(ServiceStartup(tokio::sync::Mutex::new(Some(receiver))));
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let _ = sender.send(service::control_service("start".into(), None).await);
        monitor(handle).await;
    });
    Ok(())
}

type StartupResult = Result<Option<pivor_core::ServiceStart>, pivor_core::ApiError>;

pub struct ServiceStartup(
    tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<StartupResult>>>,
);

#[tauri::command]
pub async fn take_service_startup(startup: tauri::State<'_, ServiceStartup>) -> StartupResult {
    let Some(receiver) = startup.0.lock().await.take() else {
        return Ok(None);
    };
    receiver.await.map_err(|_| {
        pivor_core::ApiError::new("startup_failed", "The service startup was interrupted")
    })?
}

fn set_tray_status(app: &AppHandle, status: TrayStatus) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = handle.state::<DesktopState>();
        let mut tray = state.tray.lock().expect("Desktop tray state poisoned");
        if tray.status != status {
            tray.status = status;
            tray.refresh(&handle);
        }
    });
}

#[tauri::command]
pub fn set_desktop_locale(app: AppHandle, locale: String) -> Result<(), String> {
    let locale = Locale::from_id(&locale).ok_or("Unsupported desktop locale")?;
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let state = handle.state::<DesktopState>();
        let mut tray = state.tray.lock().expect("Desktop tray state poisoned");
        if tray.locale != locale {
            tray.locale = locale;
            tray.refresh(&handle);
        }
    })
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn take_desktop_navigation(app: tauri::AppHandle) -> Option<DesktopNavigation> {
    app.state::<DesktopState>().navigation.lock().ok()?.take()
}
