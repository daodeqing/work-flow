use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{header, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rust_embed::Embed;
use tower_http::services::{ServeDir, ServeFile};

use crate::state::AppState;

#[derive(Embed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct EmbeddedWebAssets;

pub fn resolve_static_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    explicit.filter(|dir| !dir.to_string_lossy().trim().is_empty())
}

pub fn has_embedded_spa() -> bool {
    EmbeddedWebAssets::get("index.html").is_some()
}

pub fn attach_static_routes(
    router: Router<AppState>,
    static_dir: Option<&Path>,
) -> Router<AppState> {
    if let Some(dir) = static_dir {
        let index = dir.join("index.html");
        let service = ServeDir::new(dir).fallback(ServeFile::new(index));
        router.fallback_service(service)
    } else if has_embedded_spa() {
        router.fallback(serve_embedded_spa)
    } else {
        router
            .route("/", get(builtin_status_page))
            .route("/m", get(builtin_mobile_status_page))
    }
}

async fn serve_embedded_spa(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let rel = if raw.is_empty() { "index.html" } else { raw };

    if let Some(asset) = EmbeddedWebAssets::get(rel) {
        let mime = asset.metadata.mimetype();
        let content_type = if mime == "text/html" {
            "text/html; charset=utf-8"
        } else {
            mime
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(asset.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    // Missing files with extensions (e.g. /assets/missing.js) must return 404, not index.html.
    let last_segment = rel.rsplit('/').next().unwrap_or(rel);
    if last_segment.contains('.') {
        return StatusCode::NOT_FOUND.into_response();
    }

    if let Some(index) = EmbeddedWebAssets::get("index.html") {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(index.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    StatusCode::NOT_FOUND.into_response()
}

async fn builtin_status_page() -> impl IntoResponse {
    Html(render_status_html(
        "Work Platform Hub",
        "Local Control Plane Daemon",
    ))
}

async fn builtin_mobile_status_page() -> impl IntoResponse {
    Html(render_status_html(
        "Work Platform Mobile",
        "Mobile Light Dashboard Placeholder",
    ))
}

fn render_status_html(title: &str, subtitle: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{title}</title>
  <style>
    body {{ font-family: system-ui, -apple-system, sans-serif; margin: 2rem auto; max-width: 640px; padding: 0 1rem; color: #111827; background: #f9fafb; }}
    .card {{ background: #fff; border: 1px solid #e5e7eb; border-radius: 10px; padding: 1.25rem; }}
    code {{ background: #f3f4f6; padding: 0.15rem 0.35rem; border-radius: 4px; }}
  </style>
</head>
<body>
  <div class="card">
    <h1>{title}</h1>
    <p>{subtitle} (v{version})</p>
    <ul>
      <li>Health: <a href="/api/v1/health"><code>/api/v1/health</code></a></li>
      <li>Events SSE: <code>/api/v1/events</code></li>
      <li>MCP Streamable HTTP: <code>POST /mcp</code></li>
      <li>MCP Legacy SSE: <code>GET /sse</code></li>
    </ul>
  </div>
</body>
</html>
"#
    )
}
