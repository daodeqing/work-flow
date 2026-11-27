use std::path::Path;

use axum::body::Body;
use axum::http::{header, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rust_embed::Embed;
use tower_http::services::{ServeDir, ServeFile};

use crate::RelayState;

#[derive(Embed)]
#[folder = "../../web/dist-relay"]
#[allow_missing = true]
struct EmbeddedRelayAssets;

pub fn has_embedded_relay_pwa() -> bool {
    EmbeddedRelayAssets::get("index.html").is_some()
}

pub fn attach_static_routes(
    router: Router<RelayState>,
    static_dir: Option<&Path>,
) -> Router<RelayState> {
    if let Some(dir) = static_dir {
        let index = dir.join("index.html");
        let service = ServeDir::new(dir).fallback(ServeFile::new(index));
        router.fallback_service(service)
    } else if has_embedded_relay_pwa() {
        router.fallback(serve_embedded_relay_pwa)
    } else {
        router
            .route("/", get(builtin_relay_placeholder))
            .route("/m", get(builtin_relay_placeholder))
    }
}

fn content_type_for_path(rel: &str, guessed: &str) -> &'static str {
    if rel.ends_with(".html") || guessed == "text/html" {
        "text/html; charset=utf-8"
    } else if rel == "manifest.webmanifest" || rel.ends_with(".webmanifest") {
        "application/manifest+json; charset=utf-8"
    } else if rel.ends_with(".js") || rel.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if rel.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if rel.ends_with(".svg") {
        "image/svg+xml"
    } else if rel.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

async fn serve_embedded_relay_pwa(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let rel = if raw.is_empty() || raw == "m" || raw == "m/" {
        "index.html"
    } else {
        raw
    };

    if let Some(asset) = EmbeddedRelayAssets::get(rel) {
        let mime = asset.metadata.mimetype();
        let content_type = if mime.starts_with("image/") && !rel.ends_with(".svg") {
            mime.to_string()
        } else {
            content_type_for_path(rel, mime).to_string()
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(asset.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    // Missing dotted files (e.g. /favicon.ico, /assets/missing.js) must return 404.
    let last_segment = rel.rsplit('/').next().unwrap_or(rel);
    if last_segment.contains('.') {
        return StatusCode::NOT_FOUND.into_response();
    }

    if let Some(index) = EmbeddedRelayAssets::get("index.html") {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(index.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    StatusCode::NOT_FOUND.into_response()
}

async fn builtin_relay_placeholder() -> impl IntoResponse {
    let version = env!("CARGO_PKG_VERSION");
    Html(format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Work Platform Relay</title>
</head>
<body>
  <form id="unlock-form">
    <h1>Work Platform Relay (v{version})</h1>
    <p>Mobile PWA bundle not embedded.</p>
  </form>
</body>
</html>
"#
    ))
}
