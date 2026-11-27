use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::Request;

use crate::error::RelayError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateBucket {
    Webhook,
    Overview,
    Sync,
}

impl RateBucket {
    fn policy(self) -> (f64, f64) {
        match self {
            // 60 burst, 1 req/s refill: absorbs normal mobile capture, triggers 429 on 150-180 burst
            Self::Webhook => (60.0, 1.0),
            // 120 burst, 4 req/s refill
            Self::Overview => (120.0, 4.0),
            // 60 burst, 2 req/s refill: isolated from webhook burst
            Self::Sync => (60.0, 2.0),
        }
    }
}

#[derive(Debug, Clone)]
struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

pub struct RateLimiter {
    buckets: Mutex<HashMap<(IpAddr, RateBucket), TokenBucket>>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn check(&self, ip: IpAddr, bucket: RateBucket) -> Result<(), RelayError> {
        let now = Instant::now();
        let (capacity, refill_per_sec) = bucket.policy();

        let mut guard = self
            .buckets
            .lock()
            .map_err(|_| RelayError::internal("rate limiter mutex poisoned"))?;

        if guard.len() > 1024 {
            let max_idle = Duration::from_secs(600);
            guard.retain(|_, b| now.saturating_duration_since(b.last_refill) <= max_idle);
        }

        let entry = guard.entry((ip, bucket)).or_insert_with(|| TokenBucket {
            tokens: capacity,
            last_refill: now,
        });

        let elapsed = now
            .saturating_duration_since(entry.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            entry.tokens = (entry.tokens + elapsed * refill_per_sec).min(capacity);
            entry.last_refill = now;
        }

        if entry.tokens >= 1.0 {
            entry.tokens -= 1.0;
            Ok(())
        } else {
            Err(RelayError::rate_limited())
        }
    }
}

pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip())
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        Ok(Self(ip))
    }
}

pub fn client_ip_from_request<B>(req: &Request<B>) -> IpAddr {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}
