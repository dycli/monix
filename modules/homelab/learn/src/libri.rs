//! Unix-socket HTTP/1.1 client to `libri-core` (`client.sock`) so `learn.su.is`
//! renders and interacts with the exact same `Tutor` session as Libri desktop
//! and mobile, including live NDJSON -> SSE streaming.

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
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
        // Fetch the newest 160 events up to the current log head using `before`.
        let head_cursor = match self
            .request_json(Method::GET, &format!("/v1/sessions/{encoded}"), None, false)
            .await
        {
            Ok((200..=299, raw)) => serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v["cursor"].as_str().map(str::to_string)),
            _ => None,
        };
        let before = head_cursor
            .as_deref()
            .and_then(|c| c.parse::<u64>().ok())
            .map(|n| format!("{:012}", n.saturating_add(1)))
            .unwrap_or_else(|| "999999999999".into());

        let path = format!(
            "/v1/events?session={encoded}&before={}&limit=160&deltas=false",
            encode_query(&before)
        );
        let (status, raw) = self.request_json(Method::GET, &path, None, false).await?;
        if status >= 300 {
            return Err(format!("GET {path} -> {status}: {raw}"));
        }
        let mut events = Vec::new();
        let mut cursor = head_cursor.unwrap_or_default();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<Value>(trimmed) {
                if let Some(c) = ev.get("cursor").and_then(|v| v.as_str())
                    && c > cursor.as_str()
                {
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

    /// Follows `/v1/events?follow=true` NDJSON from `libri-core` and reshapes
    /// each line into standard Server-Sent Events (`id:` + `data:`) with
    /// periodic keepalives for browser `EventSource`.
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

        let mut path = format!(
            "/v1/events?session={}&follow=true",
            encode_query(session_id)
        );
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
            .header(header::ACCEPT, "application/x-ndjson")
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

        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(64);
        let mut upstream = resp.into_body();
        tokio::spawn(async move {
            let mut buf: Vec<u8> = Vec::new();
            loop {
                let frame_res = tokio::select! {
                    _ = tx.closed() => break,
                    next = upstream.frame() => match next {
                        Some(res) => res,
                        None => break,
                    },
                };
                let Ok(frame) = frame_res else {
                    break;
                };
                let Ok(chunk) = frame.into_data() else {
                    continue;
                };
                buf.extend_from_slice(&chunk);
                while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    let raw_line: Vec<u8> = buf.drain(..=nl).collect();
                    let line = String::from_utf8_lossy(&raw_line[..nl]).trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    let mut ev = Event::default().data(line.clone());
                    if let Ok(parsed) = serde_json::from_str::<Value>(&line)
                        && let Some(cursor) = parsed.get("cursor").and_then(|v| v.as_str())
                    {
                        ev = ev.id(cursor);
                    }
                    if tx.send(Ok(ev)).await.is_err() {
                        return;
                    }
                }
            }
        });

        let sse_stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
        let mut out = Sse::new(sse_stream)
            .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
            .into_response();
        out.headers_mut().insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-cache, no-transform"),
        );
        out.headers_mut().insert(
            "X-Accel-Buffering",
            axum::http::HeaderValue::from_static("no"),
        );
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
