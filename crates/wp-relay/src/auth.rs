use axum::http::{header, HeaderMap};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::error::RelayError;

pub fn verify_bearer_token(
    headers: &HeaderMap,
    expected_hash: &[u8; 32],
) -> Result<(), RelayError> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| RelayError::unauthorized("missing Authorization header"))?;

    let token = raw
        .strip_prefix("Bearer ")
        .ok_or_else(|| RelayError::unauthorized("Authorization header must use Bearer scheme"))?;

    if token.trim().is_empty() {
        return Err(RelayError::unauthorized("Bearer token is empty"));
    }

    let digest = Sha256::digest(token.as_bytes());
    let matches = bool::from(digest.as_slice().ct_eq(expected_hash.as_slice()));
    if !matches {
        return Err(RelayError::unauthorized("invalid Bearer token"));
    }
    Ok(())
}
