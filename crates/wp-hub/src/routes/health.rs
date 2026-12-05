use std::convert::Infallible;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use wp_core::dto::common::{HealthResponse, HubEvent};

use crate::state::AppState;
use crate::sys;

pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_sec: state.started_at.elapsed().as_secs(),
        rss_bytes: sys::process_rss_bytes(),
    })
}

pub async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => {
            let name = hub_event_name(&ev);
            match Event::default().event(name).json_data(&ev) {
                Ok(sse_ev) => Some(Ok(sse_ev)),
                Err(_) => None,
            }
        }
        Err(BroadcastStreamRecvError::Lagged(_)) => None,
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(60))
            .text("keep-alive"),
    )
}

pub fn hub_event_name(event: &HubEvent) -> &'static str {
    match event {
        HubEvent::IdeaCreated { .. } => "idea_created",
        HubEvent::ProjectUpdated { .. } => "project_updated",
        HubEvent::ProjectDeleted { .. } => "project_deleted",
        HubEvent::HandoffCreated { .. } => "handoff_created",
        HubEvent::SyncCompleted { .. } => "sync_completed",
        HubEvent::SessionIndexed { .. } => "session_indexed",
        HubEvent::WatcherSynced { .. } => "watcher_synced",
        HubEvent::SessionReplyDetected { .. } => "session_reply_detected",
        HubEvent::WorkflowUpdated { .. } => "workflow_updated",
        HubEvent::RegistryUpdated { .. } => "registry_updated",
        HubEvent::ThemeChanged { .. } => "theme_changed",
    }
}
