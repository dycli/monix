//! Unix-socket HTTP/1.1 client to `libri-core` (`client.sock`) so `learn.su.is`
//! renders and interacts with the exact same `Tutor` session as Libri desktop
//! and mobile, including live SSE streaming.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::TryStreamExt;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::UnixStream;
use uuid::Uuid;

#[derive(Clone)]
pub struct LibriBridge {
    socket_path: PathBuf,
    token_file: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TutorSessionInfo {
    pub id: String,
    pub title: String,
    pub state: String,
    pub model: String,
    pub harness: String,
    pub memory: String,
    pub last_activity: String,
    pub is_tutor: bool,
}

impl LibriBridge {
    pub fn new(socket_path: PathBuf, token_file: PathBuf) -> Self {
        Self {
            socket_path,
            token_file,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.socket_path.exists() && self.read_token().is_some()
    }

    fn read_token(&self) -> Option<String> {
        let raw = std::fs::read_to_string(&self.token_file).ok()?;
        let tok = raw.trim().to_string();
        if tok.is_empty() { None } else { Some(tok) }
    }

    async fn request_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        idempotent: bool,
    ) -> Result<(u16, String), String> {
        let token = self
            .read_token()
            .ok_or_else(|| format!("Libri token missing at {}", self.token_file.display()))?;
        let stream = UnixStream::connect(&self.socket_path)
            .await
            .map_err(|e| format!("connect {}: {e}", self.socket_path.display()))?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| format!("http1 handshake: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "application/json");
        if idempotent {
            builder = builder.header("Idempotency-Key", Uuid::new_v4().to_string());
        }
        let payload = if let Some(v) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Bytes::from(serde_json::to_vec(&v).unwrap_or_default())
        } else {
            Bytes::new()
        };
        let req = builder
            .body(Full::new(payload))
            .map_err(|e| format!("build request: {e}"))?;

        let resp = sender
            .send_request(req)
            .await
            .map_err(|e| format!("send request {path}: {e}"))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| format!("read body {path}: {e}"))?
            .to_bytes();
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }

    pub async fn list_sessions(&self) -> Result<Vec<TutorSessionInfo>, String> {
        let (status, raw) = self
            .request_json(Method::GET, "/v1/sessions", None, false)
            .await?;
        if status >= 300 {
            return Err(format!("GET /v1/sessions -> {status}: {raw}"));
        }
        let root: Value = serde_json::from_str(&raw).map_err(|e| format!("parse sessions: {e}"))?;
        let arr = root
            .get("sessions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for s in arr {
            let state = s["state"].as_str().unwrap_or("").to_string();
            let ephemeral = s["ephemeral"].as_bool().unwrap_or(false);
            let parent = s["parent"].as_str().unwrap_or("");
            if state == "closed" || ephemeral || !parent.is_empty() {
                continue;
            }
            let id = s["id"].as_str().unwrap_or("").to_string();
            if id.is_empty() {
                continue;
            }
            let labels = s.get("labels");
            let title = labels
                .and_then(|l| l.get("title"))
                .and_then(|v| v.as_str())
                .filter(|t| !t.trim().is_empty())
                .or_else(|| s["name"].as_str().filter(|t| !t.trim().is_empty()))
                .unwrap_or(&id)
                .to_string();
            let memory = labels
                .and_then(|l| l.get("memory"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let is_tutor =
                memory.eq_ignore_ascii_case("tutor") || title.eq_ignore_ascii_case("tutor");
            out.push(TutorSessionInfo {
                id,
                title,
                state,
                model: s["model"].as_str().unwrap_or("").to_string(),
                harness: s["harness"].as_str().unwrap_or("").to_string(),
                memory,
                last_activity: s["last_activity"]
                    .as_str()
                    .or_else(|| s["created"].as_str())
                    .unwrap_or("")
                    .to_string(),
                is_tutor,
            });
        }
        out.sort_by(|a, b| {
            b.is_tutor
                .cmp(&a.is_tutor)
                .then_with(|| b.last_activity.cmp(&a.last_activity))
        });
        Ok(out)
    }

    pub async fn history(&self, session_id: &str) -> Result<Value, String> {
        let encoded = encode_query(session_id);
        let path = format!("/v1/events?session={encoded}&limit=160&deltas=false");
        let (status, raw) = self.request_json(Method::GET, &path, None, false).await?;
        if status >= 300 {
            return Err(format!("GET {path} -> {status}: {raw}"));
        }
        let mut events = Vec::new();
        let mut cursor = String::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<Value>(trimmed) {
                if let Some(c) = ev.get("cursor").and_then(|v| v.as_str()) {
                    cursor = c.to_string();
                }
                events.push(ev);
            }
        }
        Ok(json!({
            "session": session_id,
            "cursor": cursor,
            "events": events,
        }))
    }

    pub async fn send_input(&self, session_id: &str, text: &str) -> Result<Value, String> {
        let encoded = encode_query(session_id);
        let path = format!("/v1/sessions/{encoded}/inputs");
        let body = json!({
            "text": text,
            "delivery": "queue",
        });
        let (status, raw) = self
            .request_json(Method::POST, &path, Some(body), true)
            .await?;
        if status >= 300 {
            return Err(format!("POST {path} -> {status}: {raw}"));
        }
        Ok(serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "ok": true })))
    }

    pub async fn interrupt(&self, session_id: &str) -> Result<Value, String> {
        let encoded = encode_query(session_id);
        let path = format!("/v1/sessions/{encoded}/interrupt");
        let (status, raw) = self
            .request_json(Method::POST, &path, Some(json!({})), false)
            .await?;
        if status >= 300 {
            return Err(format!("POST {path} -> {status}: {raw}"));
        }
        Ok(serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "ok": true })))
    }

    /// Streams `/v1/events` SSE directly from `libri-core` for the requested session.
    pub async fn stream_events(&self, session_id: &str, since: Option<&str>) -> Response {
        let Some(token) = self.read_token() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "Libri token not configured yet",
            )
                .into_response();
        };
        let stream = match UnixStream::connect(&self.socket_path).await {
            Ok(s) => s,
            Err(e) => {
                return (StatusCode::BAD_GATEWAY, format!("connect libri-core: {e}"))
                    .into_response();
            }
        };
        let (mut sender, conn) =
            match hyper::client::conn::http1::handshake(TokioIo::new(stream)).await {
                Ok(pair) => pair,
                Err(e) => {
                    return (
                        StatusCode::BAD_GATEWAY,
                        format!("libri-core handshake: {e}"),
                    )
                        .into_response();
                }
            };
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut path = format!("/v1/events?session={}", encode_query(session_id));
        if let Some(c) = since
            && !c.trim().is_empty()
        {
            path.push_str("&since=");
            path.push_str(&encode_query(c.trim()));
        }

        let req = match Request::builder()
            .method(Method::GET)
            .uri(&path)
            .header(header::HOST, "localhost")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "text/event-stream")
            .body(Full::new(Bytes::new()))
        {
            Ok(r) => r,
            Err(e) => {
                return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
            }
        };

        let resp = match sender.send_request(req).await {
            Ok(r) => r,
            Err(e) => {
                return (StatusCode::BAD_GATEWAY, format!("libri-core stream: {e}"))
                    .into_response();
            }
        };
        if !resp.status().is_success() {
            let code =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            return (code, "libri-core refused event stream").into_response();
        }

        let data_stream = resp
            .into_body()
            .into_data_stream()
            .map_err(|e| std::io::Error::other(e.to_string()));
        let mut out = Response::new(Body::from_stream(data_stream));
        *out.status_mut() = StatusCode::OK;
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        out.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-transform"),
        );
        out.headers_mut()
            .insert("X-Accel-Buffering", HeaderValue::from_static("no"));
        out
    }

    pub fn token_path(&self) -> &Path {
        &self.token_file
    }
}

fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
