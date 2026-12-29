use crate::config::{Config, RunMode};
use crate::db::{FileRecord, MetaDb};
use crate::fleet::Fleet;
use crate::metrics::Metrics;
use crate::streaming::{StreamEngine, StreamOpenError, parse_byte_range};
use crate::templates::{render_status_page, render_watch_page};
use crate::utils::{
    human_bytes, parse_hash_and_msg_id, readable_time, sanitize_filename_header, unix_now,
};
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: MetaDb,
    pub fleet: Option<Arc<Fleet>>,
    pub engine: Arc<StreamEngine>,
    pub metrics: Arc<Metrics>,
    pub start_time: Instant,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(status_handler))
        .route("/status", get(status_handler))
        .route("/status.json", get(status_json_handler))
        .route("/api/status", get(status_json_handler))
        .route("/health", get(health_handler))
        .route("/watch/{path}", get(watch_handler))
        .route("/dl/{path}", get(stream_handler).head(stream_handler))
        .route("/{path}", get(short_stream_handler).head(short_stream_handler))
        .with_state(state)
}

#[derive(serde::Deserialize, Default)]
struct StatusQuery {
    format: Option<String>,
}

fn build_status_value(state: &AppState) -> serde_json::Value {
    let uptime_secs = state.start_time.elapsed().as_secs();
    let (bot_username, connected_clients, loads) = match &state.fleet {
        Some(f) => (
            format!("@{}", f.primary.username),
            f.clients.len(),
            f.loads_snapshot(),
        ),
        None => ("offline".to_string(), 0, Vec::new()),
    };
    let loads_map: serde_json::Map<String, serde_json::Value> = loads
        .into_iter()
        .map(|(k, v)| (k, serde_json::Value::from(v)))
        .collect();
    let mode = match state.config.mode {
        RunMode::Primary => "primary",
        RunMode::Secondary => "secondary",
    };
    let bw = state.metrics.snapshot();

    json!({
        "server_status": "running",
        "engine": "auragram 1.0.2 (Rust)",
        "version": env!("CARGO_PKG_VERSION"),
        "mode": mode,
        "uptime": readable_time(uptime_secs),
        "uptime_secs": uptime_secs,
        "telegram_bot": bot_username,
        "connected_clients": connected_clients,
        "loads": loads_map,
        "active_streams": state.engine.admission.active_streams(),
        "available_stream_permits": state.engine.admission.available_stream_permits(),
        "gate_shared_chunks": state.engine.shared_chunks,
        "gate_premium_chunks": state.engine.premium_chunks,
        "pool_size": state.engine.pool_size,
        "chunk_timeout_secs": state.engine.chunk_timeout.as_secs(),
        "bandwidth_bps": bw.current_bytes_per_sec,
        "bandwidth_mib_s": bw.current_mib_s,
        "bandwidth_mbps": bw.current_mbps,
        "instant_bandwidth_mbps": bw.instant_mbps,
        "peak_bandwidth_mbps": bw.peak_mbps,
        "total_bytes_served": bw.total_bytes_served,
        "total_served_human": human_bytes(bw.total_bytes_served),
        "total_requests": bw.total_requests,
        "completed_requests": bw.completed_requests,
        "aborted_requests": bw.aborted_requests,
        "bandwidth_history_mbps": bw.bandwidth_history_mbps,
        "rss_history_mib": bw.rss_history_mib,
        "stored_files": bw.total_files,
        "total_users": bw.total_users,
        "rss_mib": bw.rss_mib,
        "peak_rss_mib": bw.peak_rss_mib,
    })
}

async fn status_json_handler(State(state): State<AppState>) -> Response {
    let mut resp = Json(build_status_value(&state)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn status_handler(
    State(state): State<AppState>,
    Query(query): Query<StatusQuery>,
    headers: HeaderMap,
) -> Response {
    let value = build_status_value(&state);
    let wants_json = query
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("json"));
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let wants_html = !wants_json && accept.contains("text/html");
    let mut resp = if wants_html {
        let initial_json = serde_json::to_string(&value).unwrap_or_else(|_| "{}".into());
        Html(render_status_page(&initial_json)).into_response()
    } else {
        Json(value).into_response()
    };
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

enum LookupError {
    NotFound,
    Forbidden,
    Internal(String),
}

impl IntoResponse for LookupError {
    fn into_response(self) -> Response {
        match self {
            Self::NotFound => (StatusCode::NOT_FOUND, "File not found or expired").into_response(),
            Self::Forbidden => (StatusCode::FORBIDDEN, "Invalid file hash").into_response(),
            Self::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response(),
        }
    }
}

fn resolve_file_record(db: &MetaDb, path: &str) -> Result<FileRecord, LookupError> {
    if let Some((hash, msg_id)) = parse_hash_and_msg_id(path) {
        let rec = db
            .get_file_by_msg_id(msg_id)
            .map_err(LookupError::Internal)?
            .ok_or(LookupError::NotFound)?;
        if rec.hash6 != hash {
            return Err(LookupError::Forbidden);
        }
        return Ok(rec);
    }
    db.get_file(path)
        .map_err(LookupError::Internal)?
        .ok_or(LookupError::NotFound)
}

async fn watch_handler(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Html<String>, LookupError> {
    let rec = resolve_file_record(&state.db, &path)?;
    let dl_url = format!("{}dl/{}", state.config.public_base_url, rec.id);
    let expires_note = rec.expires_at.map(|exp| {
        let rem = exp.saturating_sub(unix_now());
        format!("in {}", readable_time(rem))
    });
    Ok(Html(render_watch_page(
        &rec.file_name,
        &rec.mime_type,
        rec.size,
        &dl_url,
        expires_note.as_deref(),
    )))
}

async fn short_stream_handler(
    state: State<AppState>,
    method: Method,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    if parse_hash_and_msg_id(&path).is_none() {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    stream_handler(state, method, Path(path), headers).await
}

async fn stream_handler(
    State(state): State<AppState>,
    method: Method,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    let rec = match resolve_file_record(&state.db, &path) {
        Ok(r) => r,
        Err(err) => return err.into_response(),
    };

    let etag = format!("\"{}-{}\"", rec.hash6, rec.size);
    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let if_range = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok());
    let effective_range = match if_range {
        Some(cond) if cond.trim() != etag => None,
        _ => range_hdr,
    };
    if effective_range.is_none() {
        if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
            if inm.trim() == "*" || inm.split(',').any(|t| t.trim() == etag) {
                return Response::builder()
                    .status(StatusCode::NOT_MODIFIED)
                    .header(header::ETAG, etag)
                    .body(Body::empty())
                    .unwrap();
            }
        }
    }

    let range = match parse_byte_range(effective_range, rec.size) {
        Ok(r) => r,
        Err(_) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", rec.size))
                .body(Body::empty())
                .unwrap();
        }
    };

    let safe_name = sanitize_filename_header(&rec.file_name);
    let disposition = if rec.mime_type.starts_with("video/") || rec.mime_type.starts_with("audio/") {
        format!("inline; filename=\"{safe_name}\"")
    } else {
        format!("attachment; filename=\"{safe_name}\"")
    };

    let mut builder = Response::builder()
        .status(if range.is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, rec.mime_type.as_str())
        .header(header::CONTENT_LENGTH, range.content_length().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::ETAG, etag)
        .header(header::CACHE_CONTROL, "private, max-age=3600");

    if range.is_partial {
        builder = builder.header(header::CONTENT_RANGE, range.content_range_header(rec.size));
    }

    if method == Method::HEAD {
        return builder.body(Body::empty()).unwrap();
    }

    let Some(fleet) = &state.fleet else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Telegram fleet offline").into_response();
    };

    let is_premium = state.config.premium_users.contains(&rec.user_id)
        || state.db.is_premium(rec.user_id).unwrap_or(false);

    let active = match state
        .engine
        .open_range_stream(fleet, &state.db, &rec, range, is_premium)
        .await
    {
        Ok(s) => s,
        Err(StreamOpenError::Busy) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "Server busy; retry shortly").into_response();
        }
        Err(e) => {
            tracing::warn!(file_id = %rec.id, error = %e, "stream open failed");
            return (StatusCode::BAD_GATEWAY, format!("Upstream error: {e}")).into_response();
        }
    };

    if let Ok(val) = HeaderValue::from_str(&active.sources_count.to_string()) {
        builder = builder.header("x-aurastream-sources", val);
    }
    if let Ok(val) = HeaderValue::from_str(if is_premium { "premium" } else { "standard" }) {
        builder = builder.header("x-aurastream-tier", val);
    }

    // Hold admission & client leases until the HTTP response body stream completes or drops.
    state.metrics.inc_request();
    let expected_bytes = range.content_length();
    let completion = StreamOutcomeGuard {
        metrics: state.metrics.clone(),
        remaining: expected_bytes,
        finished: false,
    };
    let ActiveStreamParts {
        stream,
        admission_guard,
        clients_guard,
    } = ActiveStreamParts {
        stream: active.stream,
        admission_guard: active._admission,
        clients_guard: active._clients,
    };

    let body_stream = futures::stream::unfold(
        (stream, Some(admission_guard), Some(clients_guard), Some(completion)),
        |(mut s, adm, cls, mut done)| async move {
            match s.next().await {
                Some(Ok(chunk)) => {
                    if let Some(guard) = done.as_mut() {
                        guard.metrics.add_bytes(chunk.len());
                        guard.remaining = guard.remaining.saturating_sub(chunk.len() as u64);
                        if guard.remaining == 0 && !guard.finished {
                            guard.finished = true;
                            guard.metrics.inc_completed();
                        }
                    }
                    Some((
                        Ok::<Bytes, std::io::Error>(Bytes::from(chunk)),
                        (s, adm, cls, done),
                    ))
                }
                Some(Err(err)) => {
                    tracing::warn!(error = %err, "mid-stream transfer error");
                    let flood = err.to_string().contains("FLOOD");
                    if let Some(ref leases) = cls {
                        for lease in leases {
                            lease.client.record_error(flood);
                        }
                    }
                    if let Some(mut guard) = done.take() {
                        if !guard.finished {
                            guard.finished = true;
                            guard.metrics.inc_aborted();
                        }
                    }
                    Some((
                        Err(std::io::Error::new(
                            std::io::ErrorKind::BrokenPipe,
                            err.to_string(),
                        )),
                        (s, None, None, None),
                    ))
                }
                None => {
                    if let Some(mut guard) = done.take() {
                        if !guard.finished {
                            guard.finished = true;
                            if guard.remaining == 0 {
                                guard.metrics.inc_completed();
                            } else {
                                guard.metrics.inc_aborted();
                            }
                        }
                    }
                    None
                }
            }
        },
    );

    builder.body(Body::from_stream(body_stream)).unwrap()
}

struct StreamOutcomeGuard {
    metrics: Arc<Metrics>,
    remaining: u64,
    finished: bool,
}

impl Drop for StreamOutcomeGuard {
    fn drop(&mut self) {
        if !self.finished {
            if self.remaining == 0 {
                self.metrics.inc_completed();
            } else {
                self.metrics.inc_aborted();
            }
        }
    }
}

struct ActiveStreamParts {
    stream: auragram::transfers::RangedDownloadStream,
    admission_guard: auragram::transfers::TransferLease,
    clients_guard: Vec<crate::fleet::ClientLease>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::compute_hash6;
    use axum::body::to_bytes;
    use axum::http::Request;
    use std::collections::{BTreeMap, HashSet};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tower::ServiceExt;

    fn test_state() -> (AppState, PathBuf, FileRecord) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_path = std::env::temp_dir().join(format!("aurastream-http-{nanos}.redb"));
        let db = MetaDb::open(&db_path).unwrap();
        let hash6 = compute_hash6("sec", 777, 12);
        let (rec, _) = db
            .add_file(FileRecord {
                id: "deadbeef1234".into(),
                hash6,
                user_id: 1,
                source_chat_id: 1,
                flog_chat_id: -1001,
                flog_message_id: 12,
                doc_id: 777,
                access_hash: 1,
                file_reference: vec![1],
                dc_id: 5,
                size: 4096,
                mime_type: "video/mp4".into(),
                file_name: "clip.mp4".into(),
                supports_streaming: true,
                photo_thumb_size: None,
                created_at: unix_now(),
                expires_at: None,
                owner_bot_id: 1,
                client_refs: BTreeMap::new(),
            })
            .unwrap();
        let cfg = Arc::new(Config {
            api_id: 1,
            api_hash: "h".into(),
            bot_token: "1:t".into(),
            multi_tokens: Vec::new(),
            flog_channel: -1001,
            ulog_channel: None,
            owner_ids: HashSet::new(),
            auth_users: HashSet::new(),
            premium_users: HashSet::new(),
            banned_channels: HashSet::new(),
            force_sub: false,
            force_sub_id: None,
            updates_channel: None,
            bind_address: "127.0.0.1".into(),
            port: 8080,
            public_base_url: "http://127.0.0.1:8080/".into(),
            mode: RunMode::Primary,
            data_dir: std::env::temp_dir(),
            file_ttl_secs: 0,
            chunk_size: 1024 * 1024,
            stream_workers: 4,
            premium_stream_workers: 8,
            pool_size: 4,
            chunk_timeout_secs: 12,
            gate_shared_chunks: 4,
            gate_premium_chunks: 2,
            max_streams: 8,
            max_inflight_bytes: 16 * 1024 * 1024,
            link_hash_secret: "sec".into(),
            shortlink_enabled: false,
            shortlink_url: None,
            shortlink_api: None,
            dc_id: 2,
            use_webapp_button: false,
            ban_alert: "banned".into(),
            delete_private_source: false,
            support_contact: None,
            free_daily_links: 12,
            free_downloads_per_link: 3,
            free_speed_mb_s: 30,
            premium_speed_mb_s: 60,
            keepalive_url: None,
            keepalive_interval_secs: 300,
        });
        let engine = StreamEngine::from_config(&cfg);
        let metrics = Metrics::new();
        (
            AppState {
                config: cfg,
                db,
                fleet: None,
                engine,
                metrics,
                start_time: Instant::now(),
            },
            db_path,
            rec,
        )
    }

    #[tokio::test]
    async fn status_watch_head_hash_and_range_errors_work() {
        let (state, db_path, rec) = test_state();
        let app = build_router(state);

        let resp = app
            .clone()
            .oneshot(Request::get("/status").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("application/json"));
        let status_json: serde_json::Value = serde_json::from_slice(
            &to_bytes(resp.into_body(), 64 * 1024).await.unwrap(),
        )
        .unwrap();
        assert!(status_json.get("bandwidth_mbps").is_some());
        assert!(status_json.get("bandwidth_mib_s").is_some());
        assert!(status_json.get("peak_bandwidth_mbps").is_some());
        assert!(status_json.get("total_bytes_served").is_some());
        assert!(status_json.get("bandwidth_history_mbps").and_then(|v| v.as_array()).is_some());
        assert!(status_json.get("rss_history_mib").and_then(|v| v.as_array()).is_some());
        assert_eq!(status_json.get("pool_size").and_then(|v| v.as_u64()), Some(4));
        assert_eq!(status_json.get("chunk_timeout_secs").and_then(|v| v.as_u64()), Some(12));

        let resp = app
            .clone()
            .oneshot(
                Request::get("/status")
                    .header(header::ACCEPT, "text/html,application/xhtml+xml")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let status_html = String::from_utf8(to_bytes(resp.into_body(), 64 * 1024).await.unwrap().to_vec()).unwrap();
        assert!(status_html.contains("AuraStream"));
        assert!(status_html.contains("Live Bandwidth"));
        assert!(status_html.contains("Engine &amp; Pools"));

        let resp = app
            .clone()
            .oneshot(Request::get("/api/status").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .clone()
            .oneshot(Request::get(format!("/watch/{}", rec.id)).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let html = String::from_utf8(to_bytes(resp.into_body(), 64 * 1024).await.unwrap().to_vec()).unwrap();
        assert!(html.contains("clip.mp4"));
        assert!(html.contains("/dl/deadbeef1234"));

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(format!("/dl/{}", rec.id))
                    .header(header::RANGE, "bytes=100-199")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(resp.headers().get(header::CONTENT_LENGTH).unwrap(), "100");
        assert_eq!(
            resp.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 100-199/4096"
        );

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(format!("/{}{}", rec.hash6, rec.flog_message_id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(format!("/badhsh{}", rec.flog_message_id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let resp = app
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(format!("/dl/{}", rec.id))
                    .header(header::RANGE, "bytes=9999-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        let _ = std::fs::remove_file(&db_path);
    }
}
