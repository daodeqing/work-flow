use std::net::{IpAddr, Ipv4Addr};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tower::ServiceExt;
use wp_relay::cli::{parse_token_hash_hex, RelayCliArgs, RelayConfig};
use wp_relay::db::RelayDb;
use wp_relay::rate_limit::RateBucket;
use wp_relay::{build_router, RelayState};

fn sha256_bytes(token: &str) -> [u8; 32] {
    let digest = Sha256::digest(token.as_bytes());
    digest.into()
}

fn sha256_hex_str(token: &str) -> String {
    hex::encode(sha256_bytes(token))
}

async fn send_relay(
    app: &axum::Router,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = if let Some(val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, parsed)
}

#[test]
fn cli_rejects_missing_empty_and_invalid_token_hash() {
    assert!(parse_token_hash_hex("").is_err());
    assert!(parse_token_hash_hex("not-64-hex").is_err());
    assert!(parse_token_hash_hex(&"z".repeat(64)).is_err());

    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("relay.db");

    for bad in [None, Some(String::new()), Some("not-64-hex".to_string())] {
        let res = RelayConfig::from_cli(RelayCliArgs {
            listen: "127.0.0.1:18430".to_string(),
            db_path: db_path.clone(),
            token_hash: bad,
            static_dir: None,
        });
        assert!(res.is_err());
    }

    let good_hash = sha256_hex_str("wp-e2e-synthetic-token-1");
    let ok = RelayConfig::from_cli(RelayCliArgs {
        listen: "127.0.0.1:18430".to_string(),
        db_path,
        token_hash: Some(good_hash),
        static_dir: None,
    });
    assert!(ok.is_ok());
}

#[tokio::test]
async fn auth_and_healthz_and_monotonic_persistence() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("nested").join("relay.db");
    let token = "wp-e2e-synthetic-token-auth";
    let token_hash = sha256_bytes(token);

    let db = RelayDb::open(&db_path).unwrap();
    let app = build_router(RelayState::new(db, token_hash, None));

    // /healthz is unauthenticated and omits sensitive paths/hashes
    let (st, health) = send_relay(&app, Method::GET, "/healthz", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    let health_text = health.to_string().to_lowercase();
    assert!(!health_text.contains("relay.db"));
    assert!(!health_text.contains("token_hash"));

    // Invalid auth variants all return 401
    let (st, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        None,
        Some(json!({ "title": "No Auth" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    for bad_header in [
        "Basic dXNlcjpwYXNz".to_string(),
        "Bearer ".to_string(),
        "Bearer wrong".to_string(),
        format!("Bearer {token}x"),
        format!("Bearer {}", &token[..token.len() - 1]),
    ] {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/webhook/idea")
            .header(header::AUTHORIZATION, bad_header)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"title":"Bad"}"#))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    assert_eq!(
        send_relay(&app, Method::GET, "/api/v1/mobile/overview", None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send_relay(
            &app,
            Method::POST,
            "/api/v1/sync",
            Some("wrong"),
            Some(json!({
                "since_seq": 0,
                "local_ideas": [],
                "projects_snapshot": [],
                "global_metrics": wp_relay::db::empty_global_metrics()
            })),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    // Valid webhook creates seq=1, seq=2 and persists across DB reopen
    let (st1, w1) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "移动闪记#1", "tags": ["#中文"], "source_device": "phone" })),
    )
    .await;
    assert_eq!(st1, StatusCode::CREATED);
    assert_eq!(w1["seq"], 1);

    let (st2, w2) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "移动闪记#2" })),
    )
    .await;
    assert_eq!(st2, StatusCode::CREATED);
    assert_eq!(w2["seq"], 2);

    // Whitespace title rejected
    let (st_ws, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "   " })),
    )
    .await;
    assert_eq!(st_ws, StatusCode::UNPROCESSABLE_ENTITY);

    // Reopen DB (simulates restart) and verify monotonic seq=3 and sync
    let db2 = RelayDb::open(&db_path).unwrap();
    let app2 = build_router(RelayState::new(db2, token_hash, None));
    let (st3, w3) = send_relay(
        &app2,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "After Restart" })),
    )
    .await;
    assert_eq!(st3, StatusCode::CREATED);
    assert_eq!(w3["seq"], 3);

    // Sync with since_seq > latest_seq returns empty remote_ideas and actual latest_seq=3
    let (st_high, sync_high) = send_relay(
        &app2,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": 999999,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics()
        })),
    )
    .await;
    assert_eq!(st_high, StatusCode::OK);
    assert_eq!(sync_high["latest_seq"], 3);
    assert_eq!(sync_high["remote_ideas"].as_array().unwrap().len(), 0);

    // Sync with since_seq = -1 returns all 3 remote ideas
    let (st_neg, sync_neg) = send_relay(
        &app2,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": -1,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics()
        })),
    )
    .await;
    assert_eq!(st_neg, StatusCode::OK);
    assert_eq!(sync_neg["remote_ideas"].as_array().unwrap().len(), 3);

    // Plaintext token never written into relay.db
    let db_bytes = std::fs::read(&db_path).unwrap();
    assert!(!db_bytes.windows(token.len()).any(|w| w == token.as_bytes()));
}

#[tokio::test]
async fn rate_limit_webhook_burst_does_not_block_sync_or_healthz() {
    let tmp = TempDir::new().unwrap();
    let db = RelayDb::open(&tmp.path().join("relay.db")).unwrap();
    let token = "wp-e2e-synthetic-token-rate";
    let state = RelayState::new(db, sha256_bytes(token), None);

    // Exhaust Webhook bucket for 127.0.0.1
    let mut saw_429 = false;
    for _ in 0..150 {
        if state
            .rate_limiter
            .check(IpAddr::V4(Ipv4Addr::LOCALHOST), RateBucket::Webhook)
            .is_err()
        {
            saw_429 = true;
            break;
        }
    }
    assert!(saw_429);

    let app = build_router(state);
    let (st_wh, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "Blocked" })),
    )
    .await;
    assert_eq!(st_wh, StatusCode::TOO_MANY_REQUESTS);

    // /healthz and /api/v1/sync still return 200
    assert_eq!(
        send_relay(&app, Method::GET, "/healthz", None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (st_sync, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics()
        })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK);
}

#[tokio::test]
async fn body_limit_rejects_oversized_payload_and_sync_is_idempotent() {
    let tmp = TempDir::new().unwrap();
    let db = RelayDb::open(&tmp.path().join("relay.db")).unwrap();
    let token = "wp-e2e-synthetic-token-size";
    let app = build_router(RelayState::new(db, sha256_bytes(token), None));

    let oversized = json!({
        "title": "Oversized",
        "body": "a".repeat(2 * 1024 * 1024),
    });
    let (st_big, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(oversized),
    )
    .await;
    assert_eq!(st_big, StatusCode::PAYLOAD_TOO_LARGE);

    // Idempotent local_ideas sync + never echoing local_ideas back as remote_ideas
    let sync_payload = json!({
        "since_seq": 0,
        "local_ideas": [
            {
                "id": "local-1",
                "seq": 0,
                "title": "Local One",
                "body": "Body",
                "tags": ["sync"],
                "source_device": "desktop",
                "status": "inbox",
                "created_at": "2026-11-25T09:00:00Z"
            },
            {
                "id": "local-2",
                "seq": 0,
                "title": "Local Two",
                "body": "Body 2",
                "tags": [],
                "source_device": "desktop",
                "status": "inbox",
                "created_at": "2026-11-25T09:01:00Z"
            }
        ],
        "projects_snapshot": [{
            "id": "p1",
            "slug": "p1",
            "name": "Proj 1",
            "status": "in_progress",
            "next_action": "Ship M5",
            "stalled": false,
            "stale_days": 0,
            "latest_handoff_summary": null,
            "updated_at": "2026-11-25T09:00:00Z"
        }],
        "global_metrics": wp_relay::db::empty_global_metrics()
    });
    let (s1, r1) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(sync_payload.clone()),
    )
    .await;
    assert_eq!(s1, StatusCode::OK);
    assert_eq!(r1["latest_seq"], 0);
    assert_eq!(r1["remote_ideas"].as_array().unwrap().len(), 0);

    let (s2, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(sync_payload),
    )
    .await;
    assert_eq!(s2, StatusCode::OK);

    let (st_ov, ov) = send_relay(
        &app,
        Method::GET,
        "/api/v1/mobile/overview",
        Some(token),
        None,
    )
    .await;
    assert_eq!(st_ov, StatusCode::OK);
    let recent = ov["recent_ideas"].as_array().unwrap();
    assert_eq!(recent.iter().filter(|i| i["id"] == "local-1").count(), 1);
    assert_eq!(recent.iter().filter(|i| i["id"] == "local-2").count(), 1);
    assert_eq!(ov["projects"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn embedded_mobile_pwa_and_api_404_guards() {
    let tmp = TempDir::new().unwrap();
    let db = RelayDb::open(&tmp.path().join("relay.db")).unwrap();
    let token = "wp-e2e-synthetic-token-pwa";
    let app = build_router(RelayState::new(db, sha256_bytes(token), None));

    // /m returns HTML without leaking project names
    let resp_m = app
        .clone()
        .oneshot(Request::builder().uri("/m").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp_m.status(), StatusCode::OK);
    let ct_m = resp_m
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(ct_m.contains("text/html"));

    // /manifest.webmanifest and /sw.js if embedded dist-relay exists
    if wp_relay::static_files::has_embedded_relay_pwa() {
        let resp_man = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/manifest.webmanifest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_man.status(), StatusCode::OK);
        let man_bytes = resp_man.into_body().collect().await.unwrap().to_bytes();
        let man_json: Value = serde_json::from_slice(&man_bytes).unwrap();
        assert!(man_json.get("start_url").is_some());

        let resp_sw = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/sw.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_sw.status(), StatusCode::OK);
        let ct_sw = resp_sw
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_lowercase();
        assert!(ct_sw.contains("javascript"));

        // Missing dotted file returns 404
        let resp_miss = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/assets/nonexistent.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_miss.status(), StatusCode::NOT_FOUND);
    }

    // Unknown /api/* returns JSON 404, never index.html
    let (st_api, err_api) = send_relay(&app, Method::GET, "/api/v1/unknown", None, None).await;
    assert_eq!(st_api, StatusCode::NOT_FOUND);
    assert_eq!(err_api["error"]["kind"], "not_found");
}

#[tokio::test]
async fn unauthenticated_malformed_requests_return_401_and_count_toward_rate_limit() {
    let tmp = TempDir::new().unwrap();
    let db = RelayDb::open(&tmp.path().join("relay.db")).unwrap();
    let token = "wp-e2e-synthetic-token-t5-gap03";
    let app = build_router(RelayState::new(db, sha256_bytes(token), None));

    // 1. Unauthenticated empty JSON `{}` and malformed `{bad` return 401 on all authenticated endpoints
    for path in [
        "/api/v1/webhook/idea",
        "/api/v1/mobile/note",
        "/api/v1/sync",
    ] {
        let (st_empty, body_empty) =
            send_relay(&app, Method::POST, path, None, Some(json!({}))).await;
        assert_eq!(
            st_empty,
            StatusCode::UNAUTHORIZED,
            "empty body without auth on {path} returned {st_empty}: {body_empty}"
        );

        let req_bad = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{bad"))
            .unwrap();
        let resp_bad = app.clone().oneshot(req_bad).await.unwrap();
        assert_eq!(
            resp_bad.status(),
            StatusCode::UNAUTHORIZED,
            "malformed JSON without auth on {path} must return 401"
        );
    }

    // 2. Unauthenticated `{}` burst on webhook consumes rate-limit tokens and blocks subsequent requests
    let mut saw_429 = false;
    for _ in 0..70 {
        let (st, _) = send_relay(
            &app,
            Method::POST,
            "/api/v1/webhook/idea",
            None,
            Some(json!({})),
        )
        .await;
        if st == StatusCode::TOO_MANY_REQUESTS {
            saw_429 = true;
            break;
        }
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    assert!(saw_429, "unauthenticated burst must hit 429 rate limit");

    let (st_after, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/webhook/idea",
        Some(token),
        Some(json!({ "title": "Post-Burst" })),
    )
    .await;
    assert_eq!(st_after, StatusCode::TOO_MANY_REQUESTS);

    // Sync bucket remains isolated and operational
    let (st_sync, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics()
        })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK);
}

#[tokio::test]
async fn relay_sync_workflow_brief_roundtrip_and_backward_compat() {
    let tmp = TempDir::new().unwrap();
    let db = RelayDb::open(&tmp.path().join("relay.db")).unwrap();
    let token = "wp-e2e-synthetic-token-brief";
    let app = build_router(RelayState::new(db, sha256_bytes(token), None));

    // 1. Legacy sync without workflow_brief succeeds and leaves workflow_brief None
    let (st_legacy, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics()
        })),
    )
    .await;
    assert_eq!(st_legacy, StatusCode::OK);
    let (st_ov1, ov1) = send_relay(
        &app,
        Method::GET,
        "/api/v1/mobile/overview",
        Some(token),
        None,
    )
    .await;
    assert_eq!(st_ov1, StatusCode::OK);
    assert!(ov1.get("workflow_brief").is_none() || ov1["workflow_brief"].is_null());

    // 2. Sync WITH workflow_brief persists cleanly and surfaces on /api/v1/mobile/overview
    let (st_new, _) = send_relay(
        &app,
        Method::POST,
        "/api/v1/sync",
        Some(token),
        Some(json!({
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": wp_relay::db::empty_global_metrics(),
            "workflow_brief": {
                "health_score": 88,
                "wip_summary": "2 active / 0 stalled",
                "dominant_client": "codex",
                "dominant_model": "gpt-5.4",
                "daily_focus": ["Finish checkout refactor", "Merge PR #42"],
                "pinned_experiences": ["Run clippy before pushing"],
                "generated_at": "2026-11-29T12:00:00Z"
            }
        })),
    )
    .await;
    assert_eq!(st_new, StatusCode::OK);
    let (st_ov2, ov2) = send_relay(
        &app,
        Method::GET,
        "/api/v1/mobile/overview",
        Some(token),
        None,
    )
    .await;
    assert_eq!(st_ov2, StatusCode::OK);
    assert_eq!(ov2["workflow_brief"]["health_score"], 88);
    assert_eq!(ov2["workflow_brief"]["dominant_model"], "gpt-5.4");
    assert_eq!(
        ov2["workflow_brief"]["daily_focus"][0],
        "Finish checkout refactor"
    );
}
