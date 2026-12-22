//! Unix-socket HTTP/1.1 clients from the sandboxed `learn.service` to:
//! 1. `learn-tutor.service` (`/run/learn-tutor/tutor.sock`) — subscription-backed
//!    Socratic Tutor daemon (`claude` / `agy`), zero dependency on `libri-core`.
//! 2. `hex-speech-proxy.service` (`/run/hex-speech/api.sock`) — local STT
//!    transcription for Hold-to-Talk voice on the floating orb.

use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;

use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::UnixStream;

#[derive(Clone)]
pub struct TutorClient {
    socket_path: PathBuf,
    hex_speech_socket: PathBuf,
}

impl TutorClient {
    pub fn new(socket_path: PathBuf, hex_speech_socket: PathBuf) -> Self {
        Self {
            socket_path,
            hex_speech_socket,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.socket_path.exists()
    }

    pub fn voice_available(&self) -> bool {
        self.hex_speech_socket.exists()
    }

    async fn request_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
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
            .header(header::ACCEPT, "application/json");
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
            .map_err(|e| format!("send {path}: {e}"))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| format!("read {path}: {e}"))?
            .to_bytes();
        let val = serde_json::from_slice::<Value>(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).into_owned() }));
        Ok((status, val))
    }

    pub async fn state(&self) -> Result<Value, String> {
        let (status, val) = self.request_json(Method::GET, "/history", None).await?;
        if status >= 300 {
            return Err(format!("GET /history -> {status}: {val}"));
        }
        Ok(val)
    }

    pub async fn send(
        &self,
        text: &str,
        kind: &str,
        event_type: &str,
        engine: Option<&str>,
        proactive: bool,
    ) -> Result<Value, String> {
        let body = json!({
            "text": text,
            "kind": kind,
            "event_type": event_type,
            "engine": engine,
            "proactive": proactive,
        });
        let (status, val) = self.request_json(Method::POST, "/send", Some(body)).await?;
        if status >= 300 {
            return Err(format!("POST /send -> {status}: {val}"));
        }
        Ok(val)
    }

    pub async fn interrupt(&self) -> Result<Value, String> {
        let (status, val) = self
            .request_json(Method::POST, "/interrupt", Some(json!({})))
            .await?;
        if status >= 300 {
            return Err(format!("POST /interrupt -> {status}: {val}"));
        }
        Ok(val)
    }

    pub async fn configure(&self, engine: Option<&str>, reset: bool) -> Result<Value, String> {
        let body = json!({ "engine": engine, "reset": reset });
        let (status, val) = self
            .request_json(Method::POST, "/config", Some(body))
            .await?;
        if status >= 300 {
            return Err(format!("POST /config -> {status}: {val}"));
        }
        Ok(val)
    }

    /// Streams NDJSON from `learn-tutor` `/events` and frames it as SSE for browsers.
    pub async fn stream_events(&self) -> Response {
        let stream = match UnixStream::connect(&self.socket_path).await {
            Ok(s) => s,
            Err(e) => {
                return (StatusCode::BAD_GATEWAY, format!("connect learn-tutor: {e}"))
                    .into_response();
            }
        };
        let (mut sender, conn) =
            match hyper::client::conn::http1::handshake(TokioIo::new(stream)).await {
                Ok(pair) => pair,
                Err(e) => {
                    return (
                        StatusCode::BAD_GATEWAY,
                        format!("learn-tutor handshake: {e}"),
                    )
                        .into_response();
                }
            };
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let req = match Request::builder()
            .method(Method::GET)
            .uri("/events")
            .header(header::HOST, "localhost")
            .header(header::ACCEPT, "application/x-ndjson")
            .body(Full::new(Bytes::new()))
        {
            Ok(r) => r,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };

        let resp = match sender.send_request(req).await {
            Ok(r) => r,
            Err(e) => {
                return (StatusCode::BAD_GATEWAY, format!("learn-tutor stream: {e}"))
                    .into_response();
            }
        };
        if !resp.status().is_success() {
            let code =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            return (code, "learn-tutor refused event stream").into_response();
        }

        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(128);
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
                    if tx.send(Ok(Event::default().data(line))).await.is_err() {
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

    /// Forwards recorded WAV bytes to Water's local `hex-speech-proxy` (`/transcriptions`).
    pub async fn transcribe_wav(&self, wav_bytes: Bytes) -> Result<Value, String> {
        if !self.hex_speech_socket.exists() {
            return Err("local Hex speech proxy unavailable".into());
        }
        let stream = UnixStream::connect(&self.hex_speech_socket)
            .await
            .map_err(|e| format!("connect hex-speech: {e}"))?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| format!("hex-speech handshake: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let req = Request::builder()
            .method(Method::POST)
            .uri("/transcriptions?language=en")
            .header(header::HOST, "localhost")
            .header(header::CONTENT_TYPE, "audio/wav")
            .header(header::CONTENT_LENGTH, wav_bytes.len())
            .header(header::ACCEPT, "application/json")
            .body(Full::new(wav_bytes))
            .map_err(|e| format!("build transcription req: {e}"))?;

        let resp = tokio::time::timeout(Duration::from_secs(30), sender.send_request(req))
            .await
            .map_err(|_| "transcription timed out".to_string())?
            .map_err(|e| format!("send transcription: {e}"))?;
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| format!("read transcription: {e}"))?
            .to_bytes();
        if !status.is_success() {
            let body = String::from_utf8_lossy(&bytes);
            return Err(format!("Hex STT HTTP {status}: {body}"));
        }
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid transcription json: {e}"))?;
        let text = parsed["processed"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| parsed["transcript"].as_str().map(str::trim))
            .unwrap_or("")
            .to_string();
        Ok(json!({
            "ok": true,
            "text": text,
            "language": parsed["language"].as_str().unwrap_or("en"),
        }))
    }
}
