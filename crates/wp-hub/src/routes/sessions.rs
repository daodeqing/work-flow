use std::collections::HashSet;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use wp_core::dto::common::{ClientSource, HubEvent};
use wp_core::dto::mcp::{MemorySearchScope, SearchMemoryInput, SearchMemoryOutput};
use wp_core::dto::sessions::{
    ExportSessionsZipRequest, IndexSessionsRequest, IndexSessionsResponse, SessionDetailDto,
    SessionSearchQuery, SessionSearchResponse,
};

use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchSessionsHttpQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub client: Option<ClientSource>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub recent: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchMemoryQuery {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub scope: Option<MemorySearchScope>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn index_sessions(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<IndexSessionsRequest>,
) -> Result<Json<IndexSessionsResponse>, ApiError> {
    let resp = state.run_core(move |core| core.index_sessions(req)).await?;
    state.emit_event(HubEvent::SessionIndexed {
        indexed_files: resp.indexed_files,
        indexed_messages: resp.indexed_messages,
    });
    Ok(Json(resp))
}

pub async fn search_sessions(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<SearchSessionsHttpQuery>,
) -> Result<Json<SessionSearchResponse>, ApiError> {
    let resp = state
        .run_core(move |core| {
            if query.q.trim().is_empty() && query.recent == Some(true) {
                core.list_recent_sessions(query.client, query.limit)
            } else {
                core.search_sessions(SessionSearchQuery {
                    q: query.q,
                    client: query.client,
                    limit: query.limit,
                })
            }
        })
        .await?;
    Ok(Json(resp))
}

pub async fn search_memory(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<SearchMemoryQuery>,
) -> Result<Json<SearchMemoryOutput>, ApiError> {
    let query_str = q.query.or(q.q).unwrap_or_default();
    let input = SearchMemoryInput {
        query: query_str,
        scope: q.scope,
        project_id: q.project_id,
        limit: q.limit,
    };
    let resp = state
        .run_core(move |core| core.search_memory(input))
        .await?;
    Ok(Json(resp))
}

pub async fn get_session_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionDetailDto>, ApiError> {
    let clean_id = id.trim().to_string();
    if clean_id.is_empty() {
        return Err(ApiError::bad_request("session id must not be empty"));
    }
    let detail = state
        .run_core(move |core| core.get_session_detail(&clean_id))
        .await?;
    Ok(Json(detail))
}

pub async fn export_session_zip(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let clean_id = id.trim().to_string();
    if clean_id.is_empty() {
        return Err(ApiError::bad_request("session id must not be empty"));
    }
    let outcome = state
        .run_core(move |core| core.export_session_zip(&clean_id))
        .await?;
    zip_attachment_response(&outcome.filename, outcome.bytes)
}

pub async fn export_sessions_zip(
    State(state): State<AppState>,
    AppJson(req): AppJson<ExportSessionsZipRequest>,
) -> Result<Response, ApiError> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(req.ids.len());
    for raw in req.ids {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            deduped.push(trimmed);
        }
    }
    if deduped.is_empty() {
        return Err(ApiError::bad_request(
            "ids must contain at least one session id",
        ));
    }
    let outcome = state
        .run_core(move |core| core.export_sessions_zip(&deduped))
        .await?;
    zip_attachment_response(&outcome.filename, outcome.bytes)
}

fn sanitize_header_filename(raw: &str) -> String {
    let base = raw.strip_suffix(".zip").unwrap_or(raw);
    let mut out = String::with_capacity(base.len().min(64));
    let mut prev_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let clean = out.trim_matches(|c| c == '-' || c == '.');
    if clean.is_empty() {
        "session-export.zip".to_string()
    } else {
        format!("{clean}.zip")
    }
}

fn zip_attachment_response(filename: &str, bytes: Vec<u8>) -> Result<Response, ApiError> {
    let safe_name = sanitize_header_filename(filename);
    let disp = format!("attachment; filename=\"{safe_name}\"");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, disp)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|err| ApiError::internal(format!("failed to build zip response: {err}")))
}
