use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    NotFound,
    Validation,
    Conflict,
    PathSafety,
    Git,
    Database,
    Io,
    Integrity,
    Config,
}

#[derive(Debug, Error)]
pub enum WpError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("path safety error: {0}")]
    PathSafety(String),

    #[error("git error: {0}")]
    Git(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("io error: {0}")]
    Io(String),

    #[error("integrity error: {0}")]
    Integrity(String),

    #[error("config error: {0}")]
    Config(String),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl WpError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::NotFound(_) => ErrorKind::NotFound,
            Self::Validation(_) => ErrorKind::Validation,
            Self::Conflict(_) => ErrorKind::Conflict,
            Self::PathSafety(_) => ErrorKind::PathSafety,
            Self::Git(_) => ErrorKind::Git,
            Self::Database(_) => ErrorKind::Database,
            Self::Io(_) => ErrorKind::Io,
            Self::Integrity(_) => ErrorKind::Integrity,
            Self::Config(_) => ErrorKind::Config,
            Self::Json(_) => ErrorKind::Validation,
        }
    }
}

#[cfg(feature = "full")]
impl From<rusqlite::Error> for WpError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err.to_string())
    }
}

#[cfg(feature = "full")]
impl From<std::io::Error> for WpError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

#[cfg(feature = "full")]
impl From<toml::de::Error> for WpError {
    fn from(err: toml::de::Error) -> Self {
        Self::Config(err.to_string())
    }
}

#[cfg(feature = "full")]
impl From<toml::ser::Error> for WpError {
    fn from(err: toml::ser::Error) -> Self {
        Self::Config(err.to_string())
    }
}

#[cfg(feature = "full")]
impl From<toml_edit::TomlError> for WpError {
    fn from(err: toml_edit::TomlError) -> Self {
        Self::Config(err.to_string())
    }
}

pub type WpResult<T> = Result<T, WpError>;
