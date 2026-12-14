use super::{Backend, PivorMcp, TaskManager};
use pivor_core::{McpConnectionEvent, ServiceLogLevel};
use rmcp::{RoleServer, model::Implementation, service::RequestContext};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const MAX_RECENT_CLIENTS: usize = 64;

#[derive(Default)]
pub(super) struct RecentConnections {
    saved: Mutex<VecDeque<(McpConnectionEvent, Instant)>>,
}

impl PivorMcp {
    pub(crate) fn http_factory(manager: TaskManager) -> impl Fn() -> std::io::Result<Self> {
        let recent = Arc::new(RecentConnections::default());
        move || {
            Ok(Self::with_history(
                Backend::Local(manager.clone()),
                recent.clone(),
            ))
        }
    }

    pub(super) fn tracks_connections(&self) -> bool {
        !self.nested
            && (matches!(self.backend, Backend::Local(_))
                || std::env::var_os("PIVOR_MCP_DIAGNOSTIC").is_none())
    }

    pub(super) fn request_client(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Option<Implementation> {
        if !self.tracks_connections() || context.meta.protocol_version()?.has_initialize() {
            return None;
        }
        let info = match context.peer.peer_info() {
            Some(_) => context.meta.client_info(),
            None => context.client_info(),
        }?;
        info.name
            .chars()
            .any(|c| !c.is_whitespace() && !c.is_control())
            .then_some(info)
    }

    pub(super) async fn record_request(&self, context: &RequestContext<RoleServer>) {
        if let Some(info) = self.request_client(context) {
            self.record_client(&info).await;
        }
    }

    pub(super) async fn record_client(&self, info: &Implementation) {
        let mut recent = self.recent_connections.saved.lock().await;
        while recent
            .front()
            .is_some_and(|(_, saved)| saved.elapsed() >= REFRESH_INTERVAL)
        {
            recent.pop_front();
        }
        if recent.iter().any(|(event, _)| {
            event.client_id == self.connection_source.client_id
                && event.config_key == self.connection_source.config_key
                && event.transport == self.connection_source.transport
                && event.client_name == info.name
                && event.client_version == info.version
        }) {
            return;
        }
        if let Some(event) = self.save_connection(info).await {
            if recent.len() == MAX_RECENT_CLIENTS {
                recent.pop_front();
            }
            recent.push_back((event, Instant::now()));
        }
    }

    pub(super) async fn save_connection(
        &self,
        info: &Implementation,
    ) -> Option<McpConnectionEvent> {
        let mut event = self.connection_source.clone();
        event.client_name = info.name.clone();
        event.client_version = info.version.clone();
        let save = async {
            let result = match &self.backend {
                Backend::Local(manager) => manager.record_connection(event.clone()).await,
                Backend::Remote(client) => client.record_connection(&event).await,
            };
            if let Err(error) = result {
                crate::service_log::record(
                    ServiceLogLevel::Warn,
                    "service/mcp",
                    "Could not save the MCP connection record",
                    Some(error.code),
                );
                return None;
            }
            Some(event)
        };
        match &self.backend {
            Backend::Local(manager) => manager.with_service_log(save).await,
            Backend::Remote(_) => save.await,
        }
    }
}
