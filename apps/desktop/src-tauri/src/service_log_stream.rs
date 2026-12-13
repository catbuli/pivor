use pivor_client::{ServiceClient, default_data_dir};
use std::time::Duration;
use tauri::{Emitter, Manager};

pub struct ServiceLogStream {
    listener: tauri::async_runtime::JoinHandle<()>,
}

impl ServiceLogStream {
    pub fn start(app: &tauri::AppHandle) {
        let listener = tauri::async_runtime::spawn(listen(app.clone()));
        app.manage(Self { listener });
    }

    pub fn stop(&self) {
        self.listener.abort();
    }
}

async fn listen(app: tauri::AppHandle) {
    let data_dir = default_data_dir();
    loop {
        if let Ok(client) = ServiceClient::for_desktop(&data_dir).await {
            let _ = client
                .watch_service_logs(
                    || {},
                    |entry| {
                        let _ = app.emit("service-log", entry);
                    },
                )
                .await;
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}
