use axum::body::Bytes;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::de::DeserializeOwned;
use serde::Serialize;
use wp_core::WpError;

#[derive(Debug, Clone, Serialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorDetail {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub kind: String,
    pub code: Option<String>,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl ApiError {
    pub fn new(status: StatusCode, kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            kind: kind.into(),
            code: None,
            message: message.into(),
        }
    }

    pub fn with_code(
        status: StatusCode,
        kind: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            kind: kind.into(),
            code: Some(code.into()),
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", message)
    }

    pub fn relay_not_configured() -> Self {
        Self::with_code(
            StatusCode::BAD_REQUEST,
            "config",
            "relay_not_configured",
            "relay_url is not configured in settings",
        )
    }

    pub fn relay_token_not_configured() -> Self {
        Self::with_code(
            StatusCode::BAD_REQUEST,
            "config",
            "relay_token_not_configured",
            "relay_token is not configured in environment or settings",
        )
    }

    pub fn relay_sync_failed(message: impl Into<String>) -> Self {
        Self::with_code(
            StatusCode::BAD_GATEWAY,
            "relay_sync_failed",
            "relay_sync_failed",
            message,
        )
    }

    pub fn relay_not_implemented() -> Self {
        Self::with_code(
            StatusCode::NOT_IMPLEMENTED,
            "not_implemented",
            "relay_sync_not_enabled",
            "cloud relay sync client is scheduled for M5",
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl From<WpError> for ApiError {
    fn from(err: WpError) -> Self {
        match err {
            WpError::NotFound(msg) => Self::new(StatusCode::NOT_FOUND, "not_found", msg),
            WpError::Json(err) => {
                Self::new(StatusCode::BAD_REQUEST, "bad_request", err.to_string())
            }
            WpError::PathSafety(msg) => Self::new(StatusCode::BAD_REQUEST, "path_safety", msg),
            WpError::Validation(msg) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", msg)
            }
            WpError::Conflict(msg) => Self::new(StatusCode::CONFLICT, "conflict", msg),
            WpError::Integrity(msg) => Self::new(StatusCode::CONFLICT, "integrity", msg),
            WpError::Config(msg) => Self::new(StatusCode::BAD_REQUEST, "config", msg),
            WpError::Git(msg) => {
                let lower = msg.to_ascii_lowercase();
                let status = if lower.contains("not a git repository")
                    || lower.contains("unborn")
                    || lower.contains("local_path")
                    || lower.contains("no wip")
                    || lower.contains("not found")
                {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                };
                Self::new(status, "git", msg)
            }
            WpError::Database(msg) => Self::new(StatusCode::INTERNAL_SERVER_ERROR, "database", msg),
            WpError::Io(msg) => Self::new(StatusCode::INTERNAL_SERVER_ERROR, "io", msg),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                kind: self.kind,
                code: self.code,
                message: self.message,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(val)) => Ok(Self(val)),
            Err(rejection) => Err(map_json_rejection(rejection)),
        }
    }
}

fn map_json_rejection(rejection: JsonRejection) -> ApiError {
    ApiError::bad_request(rejection.body_text())
}

pub struct OptionalJson<T>(pub T);

impl<S, T> FromRequest<S> for OptionalJson<T>
where
    T: DeserializeOwned + Default,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(|err| ApiError::bad_request(format!("failed to read request body: {err}")))?;
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(Self(T::default()));
        }
        let parsed = serde_json::from_slice::<T>(&bytes)
            .map_err(|err| ApiError::bad_request(format!("invalid JSON body: {err}")))?;
        Ok(Self(parsed))
    }
}

pub struct AppQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for AppQuery<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(val)) => Ok(Self(val)),
            Err(rejection) => Err(map_query_rejection(rejection)),
        }
    }
}

fn map_query_rejection(rejection: QueryRejection) -> ApiError {
    ApiError::bad_request(rejection.body_text())
}
