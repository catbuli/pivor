use pivor_client::{ServiceClient, default_data_dir};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{Emitter, Manager};

pub struct TaskStream {
    connected: Arc<AtomicBool>,
    listener: tauri::async_runtime::JoinHandle<()>,
}

impl TaskStream {
    pub fn start(app: &tauri::AppHandle) {
        let connected = Arc::new(AtomicBool::new(false));
        let listener = tauri::async_runtime::spawn(listen(app.clone(), connected.clone()));
        app.manage(Self {
            connected,
            listener,
        });
    }

    pub fn stop(&self) {
        self.listener.abort();
    }
}

#[tauri::command]
pub fn task_stream_connected(stream: tauri::State<'_, TaskStream>) -> bool {
    stream.connected.load(Ordering::SeqCst)
}

async fn listen(app: tauri::AppHandle, connected: Arc<AtomicBool>) {
    let data_dir = default_data_dir();
    loop {
        if let Ok(client) = ServiceClient::for_desktop(&data_dir).await {
            let _ = client
                .watch_task_events(
                    || {
                        connected.store(true, Ordering::SeqCst);
                        let _ = app.emit("pivor://task-stream-status", true);
                    },
                    |event| {
                        let _ = app.emit("pivor://task-event", event);
                    },
                )
                .await;
        }
        if connected.swap(false, Ordering::SeqCst) {
            let _ = app.emit("pivor://task-stream-status", false);
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}
