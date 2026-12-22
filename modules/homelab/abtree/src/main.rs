//! Password-gated family tree gateway and contribution inbox.
//! Family Tree & Migration Atlas.
//!
//! Served on Water at `https://abtree.su.is/` (tailnet) and proxied from Air at
//! `https://su.is/abtree/` with `X-Forwarded-Prefix: /abtree`.
//!
//! Environment:
//! - `ABTREE_LISTEN`: loopback bind address, e.g. `127.0.0.1:8982`.
//! - `ABTREE_STATE`: writable directory for `abtree.db` and `uploads/`.
//! - `ABTREE_SITE_DIR`: read-only directory containing the built static atlas
//!   (e.g. `/var/lib/labs/arthur-tree`).

mod chat;
mod store;

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Form, Multipart, Path as AxumPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use axum::routing::{get, patch, post};
use serde::Deserialize;
use serde_json::json;

use chat::{ChatEngine, ChatError, ChatRequest};
use store::{Error, NewSubmission, Role, Store, SubmissionPatch, random_hex};

const LOGIN_HTML: &str = include_str!("login.html");
const REVIEW_HTML: &str = include_str!("review.html");
const COOKIE: &str = "abtree_session";
const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;
/// One year: relatives sign in once on their phone and stay signed in.
const SESSION_MAX_AGE: u32 = 365 * 24 * 3600;
const LOGIN_RATE_WINDOW: Duration = Duration::from_secs(60);
const LOGIN_RATE_PER_IP: usize = 10;
const LOGIN_RATE_GLOBAL: usize = 40;
const LOGIN_RATE_MAX_KEYS: usize = 1024;

#[derive(Default)]
struct LoginRateState {
    per_ip: HashMap<String, VecDeque<Instant>>,
    global: VecDeque<Instant>,
}

struct LoginLimiter {
    state: Mutex<LoginRateState>,
}

impl LoginLimiter {
    fn new() -> Self {
        Self {
            state: Mutex::new(LoginRateState::default()),
        }
    }

    fn allow(&self, ip_key: &str) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        while let Some(&front) = st.global.front() {
            if now.duration_since(front) > LOGIN_RATE_WINDOW {
                st.global.pop_front();
            } else {
                break;
            }
        }
        st.per_ip.retain(|_, q| {
            while let Some(&front) = q.front() {
                if now.duration_since(front) > LOGIN_RATE_WINDOW {
                    q.pop_front();
                } else {
                    break;
                }
            }
            !q.is_empty()
        });
        if st.global.len() >= LOGIN_RATE_GLOBAL {
            return false;
        }
        if !st.per_ip.contains_key(ip_key) && st.per_ip.len() >= LOGIN_RATE_MAX_KEYS {
            return false;
        }
        let q = st.per_ip.entry(ip_key.to_owned()).or_default();
        if q.len() >= LOGIN_RATE_PER_IP {
            return false;
        }
        q.push_back(now);
        st.global.push_back(now);
        true
    }
}

#[derive(Clone)]
struct AppState {
    store: Arc<Mutex<Store>>,
    site_dir: Arc<PathBuf>,
    chat: Arc<ChatEngine>,
    login_limiter: Arc<LoginLimiter>,
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn err_response(e: Error) -> Response {
    match e {
        Error::Bad(why) => (StatusCode::BAD_REQUEST, why).into_response(),
        Error::Missing => (StatusCode::NOT_FOUND, "not found").into_response(),
        Error::Db(e) => {
            eprintln!("abtree db error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
        Error::Io(e) => {
            eprintln!("abtree io error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response()
        }
    }
}

fn forwarded_prefix(headers: &HeaderMap) -> String {
    let Some(raw) = headers
        .get("x-forwarded-prefix")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    else {
        return String::new();
    };
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(seg) = trimmed.strip_prefix('/') else {
        return String::new();
    };
    if seg.is_empty()
        || seg.len() > 64
        || !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return String::new();
    }
    format!("/{seg}")
}

/// First-run bootstrap (before an admin password is set) is only permitted on
/// the direct tailnet vhost (`abtree.su.is`, no `X-Forwarded-Prefix`).
fn is_tailnet_direct(headers: &HeaderMap) -> bool {
    !headers.contains_key("x-forwarded-prefix")
}

fn client_ip_key(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .unwrap_or("direct")
        .to_owned()
}

fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .map(str::to_owned)
}

fn cookie_header(headers: &HeaderMap, value: &str, max_age: u32) -> (header::HeaderName, String) {
    let prefix = forwarded_prefix(headers);
    let path = if prefix.is_empty() { "/" } else { &prefix };
    (
        header::SET_COOKIE,
        format!("{COOKIE}={value}; Path={path}; Max-Age={max_age}; HttpOnly; Secure; SameSite=Lax"),
    )
}

fn login_page(message: Option<&str>) -> Html<String> {
    let block = match message {
        Some(m) => format!("<p class=\"wrong\">{m}</p>"),
        None => String::new(),
    };
    Html(LOGIN_HTML.replace("<!--message-->", &block))
}

fn current_role(app: &AppState, headers: &HeaderMap) -> Result<Option<Role>, Error> {
    let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
    store.role(
        session_cookie(headers).as_deref(),
        is_tailnet_direct(headers),
    )
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.entry(header::CACHE_CONTROL)
        .or_insert_with(|| HeaderValue::from_static("private, no-store"));
    res
}

async fn require_family(State(app): State<AppState>, req: Request, next: Next) -> Response {
    match current_role(&app, req.headers()) {
        Ok(Some(_)) => next.run(req).await,
        Ok(None) => (StatusCode::UNAUTHORIZED, "sign in required").into_response(),
        Err(e) => err_response(e),
    }
}

async fn require_admin(State(app): State<AppState>, req: Request, next: Next) -> Response {
    match current_role(&app, req.headers()) {
        Ok(Some(Role::Admin)) => next.run(req).await,
        Ok(Some(Role::Family)) => {
            (StatusCode::FORBIDDEN, "admin password required").into_response()
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "sign in required").into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct PasswordForm {
    password: String,
}

async fn get_login(State(app): State<AppState>, headers: HeaderMap) -> Response {
    match current_role(&app, &headers) {
        Ok(Some(_)) => {
            let prefix = forwarded_prefix(&headers);
            let target = if prefix.is_empty() {
                "/".to_owned()
            } else {
                format!("{prefix}/")
            };
            Redirect::to(&target).into_response()
        }
        Ok(None) => {
            let admin_set = app
                .store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .passwords()
                .map(|p| p.admin)
                .unwrap_or(false);
            if !admin_set {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    login_page(Some("This archive is not configured yet.")),
                )
                    .into_response();
            }
            login_page(None).into_response()
        }
        Err(e) => err_response(e),
    }
}

async fn sign_in(
    State(app): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<PasswordForm>,
) -> Response {
    let ip_key = client_ip_key(&headers);
    if !app.login_limiter.allow(&ip_key) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            login_page(Some(
                "Too many login attempts. Please wait a minute and try again.",
            )),
        )
            .into_response();
    }
    let hashes = {
        let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
        match store.password_hashes() {
            Ok(h) => h,
            Err(e) => return err_response(e),
        }
    };
    let password = f.password;
    let matched =
        match tokio::task::spawn_blocking(move || store::verify_password(&hashes, &password)).await
        {
            Ok(role) => role,
            Err(_) => {
                return (StatusCode::INTERNAL_SERVER_ERROR, "auth worker failed").into_response();
            }
        };
    match matched {
        Some(role) => {
            let tok = {
                let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
                match store.create_session(role) {
                    Ok(t) => t,
                    Err(e) => return err_response(e),
                }
            };
            let prefix = forwarded_prefix(&headers);
            let target = if prefix.is_empty() {
                "/".to_owned()
            } else {
                format!("{prefix}/")
            };
            (
                [cookie_header(&headers, &tok, SESSION_MAX_AGE)],
                Redirect::to(&target),
            )
                .into_response()
        }
        None => {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            (
                StatusCode::UNAUTHORIZED,
                login_page(Some("Incorrect password. Please try again.")),
            )
                .into_response()
        }
    }
}

async fn sign_out(State(app): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(tok) = session_cookie(&headers) {
        let _ = app
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .sign_out(&tok);
    }
    let prefix = forwarded_prefix(&headers);
    let target = if prefix.is_empty() {
        "/".to_owned()
    } else {
        format!("{prefix}/")
    };
    ([cookie_header(&headers, "", 0)], Redirect::to(&target)).into_response()
}

async fn api_me(State(app): State<AppState>, headers: HeaderMap) -> Response {
    match current_role(&app, &headers) {
        Ok(Some(role)) => {
            let chat_enabled = app
                .store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_ai_config()
                .map(|c| c.has_key)
                .unwrap_or(false);
            Json(json!({
                "role": role.as_str(),
                "canReview": role == Role::Admin,
                "canContribute": true,
                "chatEnabled": chat_enabled
            }))
            .into_response()
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "sign in required").into_response(),
        Err(e) => err_response(e),
    }
}

async fn api_chat(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChatRequest>,
) -> Response {
    let session_key = session_cookie(&headers).unwrap_or_else(|| "tailnet-admin".to_owned());
    if let Err(ChatError::RateLimited) = app.chat.check_rate_limit(&session_key) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "You've reached the hourly chat limit. Please try again shortly or use the Direct Upload tab.",
        )
            .into_response();
    }

    let (api_key, model) = match app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_ai_secret()
    {
        Ok((Some(k), m)) => (k, m),
        Ok((None, _)) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "The AI Family Guide isn't configured yet — an admin can add the Anthropic API key in Review settings.",
            )
                .into_response();
        }
        Err(e) => return err_response(e),
    };

    let engine = Arc::clone(&app.chat);
    let store = Arc::clone(&app.store);
    let result =
        tokio::task::spawn_blocking(move || engine.run_chat(&store, &api_key, &model, req)).await;
    match result {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(ChatError::RateLimited)) => (
            StatusCode::TOO_MANY_REQUESTS,
            "Hourly chat limit reached. Please try again later.",
        )
            .into_response(),
        Ok(Err(ChatError::BadRequest(msg))) => (StatusCode::BAD_REQUEST, msg).into_response(),
        Ok(Err(ChatError::Upstream(msg))) => {
            eprintln!("abtree chat error: {msg}");
            (StatusCode::BAD_GATEWAY, msg).into_response()
        }
        Err(e) => {
            eprintln!("abtree chat task join error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "chat worker failed").into_response()
        }
    }
}

fn allowed_extension(orig_name: &str) -> Option<&'static str> {
    let ext = Path::new(orig_name)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some("pdf"),
        "jpg" | "jpeg" => Some("jpg"),
        "png" => Some("png"),
        "webp" => Some("webp"),
        "heic" | "heif" => Some("heic"),
        "tif" | "tiff" => Some("tif"),
        "gif" => Some("gif"),
        "txt" => Some("txt"),
        "ged" => Some("ged"),
        _ => None,
    }
}

fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "pdf" => "application/pdf",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "tif" => "image/tiff",
        "gif" => "image/gif",
        "txt" | "ged" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn sanitize_display_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment");
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '"')
        .take(140)
        .collect();
    if clean.is_empty() {
        "attachment".to_owned()
    } else {
        clean
    }
}

/// Validates uploaded file contents against magic-byte headers and rejects
/// active/scriptable payloads (such as PDF JavaScript/Launch actions or spoofed files).
fn verify_upload_bytes(ext: &str, bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.len() < 4 {
        return Err("uploaded file is too small or corrupted");
    }
    match ext {
        "jpg" => {
            if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return Err("file does not look like a valid JPEG image");
            }
        }
        "png" => {
            if !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
                return Err("file does not look like a valid PNG image");
            }
        }
        "webp" => {
            if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
                return Err("file does not look like a valid WebP image");
            }
        }
        "gif" => {
            if !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
                return Err("file does not look like a valid GIF image");
            }
        }
        "tif" => {
            if !(bytes.starts_with(&[b'I', b'I', 0x2A, 0x00])
                || bytes.starts_with(&[b'M', b'M', 0x00, 0x2A]))
            {
                return Err("file does not look like a valid TIFF image");
            }
        }
        "heic" => {
            if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
                return Err("file does not look like a valid HEIC/HEIF photo");
            }
            let brand = &bytes[8..12];
            let valid_brand = matches!(
                brand,
                b"heic"
                    | b"heix"
                    | b"hevc"
                    | b"hevx"
                    | b"mif1"
                    | b"msf1"
                    | b"heis"
                    | b"hevm"
                    | b"heim"
            );
            if !valid_brand {
                return Err("unsupported HEIC/HEIF container brand");
            }
        }
        "pdf" => {
            // Allow leading whitespace/BOM before %PDF-
            let head = &bytes[..bytes.len().min(1024)];
            if !head.windows(5).any(|w| w == b"%PDF-") {
                return Err("file does not look like a valid PDF document");
            }
            // Reject active/scriptable PDF features never present in normal scanned documents.
            const BLOCKED_PDF_TOKENS: &[&[u8]] = &[
                b"/JavaScript",
                b"/JS ",
                b"/JS(",
                b"/JS<",
                b"/Launch",
                b"/OpenAction",
                b"/RichMedia",
                b"/XFA",
                b"/EmbeddedFile",
            ];
            for tok in BLOCKED_PDF_TOKENS {
                if bytes.windows(tok.len()).any(|w| w == *tok) {
                    return Err(
                        "PDF contains active scripts or embedded attachments and was blocked for safety",
                    );
                }
            }
        }
        "txt" | "ged" => {
            if bytes.contains(&0) {
                return Err("text file contains binary bytes and was rejected");
            }
            let Ok(text) = std::str::from_utf8(bytes) else {
                return Err("text file is not valid UTF-8");
            };
            let lower = text.to_ascii_lowercase();
            if lower.contains("<script")
                || lower.contains("<!doctype html")
                || lower.contains("<html")
            {
                return Err("HTML/script content is not allowed in text uploads");
            }
        }
        _ => return Err("unsupported file type"),
    }
    Ok(())
}

async fn create_submission(State(app): State<AppState>, mut multipart: Multipart) -> Response {
    let mut contributor_name = String::new();
    let mut contact = String::new();
    let mut person_id = String::new();
    let mut person_name = String::new();
    let mut kind = String::from("note");
    let mut note = String::new();
    let mut file_orig_name = String::new();
    let mut file_stored_name = String::new();
    let mut file_mime = String::new();
    let mut file_bytes: Option<Vec<u8>> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_owned();
        if name == "file" {
            let fname = field.file_name().unwrap_or("").to_owned();
            let bytes = match field.bytes().await {
                Ok(b) => b,
                Err(_) => {
                    return (StatusCode::BAD_REQUEST, "failed to read uploaded file")
                        .into_response();
                }
            };
            if bytes.is_empty() {
                continue;
            }
            if bytes.len() > MAX_UPLOAD_BYTES {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "file exceeds the 25 MB upload limit",
                )
                    .into_response();
            }
            let Some(ext) = allowed_extension(&fname) else {
                return (
                    StatusCode::BAD_REQUEST,
                    "unsupported file type (allowed: PDF, JPG, PNG, WEBP, HEIC, TIFF, GIF, TXT, GED)",
                )
                    .into_response();
            };
            if let Err(why) = verify_upload_bytes(ext, &bytes) {
                return (StatusCode::BAD_REQUEST, why).into_response();
            }
            file_orig_name = sanitize_display_filename(&fname);
            file_stored_name = format!("{}.{ext}", random_hex(16));
            file_mime = mime_for_ext(ext).to_owned();
            file_bytes = Some(bytes.to_vec());
        } else {
            let val = match field.text().await {
                Ok(t) => t,
                Err(_) => continue,
            };
            match name.as_str() {
                "contributor_name" => contributor_name = val,
                "contact" => contact = val,
                "person_id" => person_id = val,
                "person_name" => person_name = val,
                "kind" => kind = val,
                "note" => note = val,
                _ => {}
            }
        }
    }

    let uploads_dir = {
        let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
        store.uploads_dir().to_path_buf()
    };

    let mut file_size = 0i64;
    if let Some(bytes) = file_bytes {
        file_size = bytes.len() as i64;
        let dest = uploads_dir.join(&file_stored_name);
        if let Err(e) = fs::write(&dest, &bytes) {
            return err_response(Error::Io(e));
        }
        let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o640));
    }

    let orig_name_ret = file_orig_name.clone();
    let res = {
        let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
        store.add_submission(NewSubmission {
            contributor_name,
            contact,
            person_id,
            person_name,
            kind,
            note,
            file_orig_name,
            file_stored_name: file_stored_name.clone(),
            file_mime,
            file_size,
        })
    };

    match res {
        Ok(id) => (
            StatusCode::CREATED,
            Json(json!({
                "id": id,
                "ok": true,
                "fileName": orig_name_ret,
                "fileSize": file_size
            })),
        )
            .into_response(),
        Err(e) => {
            if !file_stored_name.is_empty() {
                let _ = fs::remove_file(uploads_dir.join(&file_stored_name));
            }
            err_response(e)
        }
    }
}

async fn review_page(State(app): State<AppState>, headers: HeaderMap) -> Response {
    match current_role(&app, &headers) {
        Ok(Some(Role::Admin)) => Html(REVIEW_HTML).into_response(),
        Ok(Some(Role::Family)) => (
            StatusCode::FORBIDDEN,
            login_page(Some(
                "Sign in with the Admin password to open the Review Inbox.",
            )),
        )
            .into_response(),
        Ok(None) => (StatusCode::UNAUTHORIZED, login_page(None)).into_response(),
        Err(e) => err_response(e),
    }
}

async fn list_submissions(State(app): State<AppState>) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .list_submissions();
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

async fn patch_submission(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<SubmissionPatch>,
) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .patch_submission(id, body);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

async fn delete_submission(State(app): State<AppState>, AxumPath(id): AxumPath<i64>) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .delete_submission(id);
    match res {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err_response(e),
    }
}

fn safe_disposition_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| {
            c.is_ascii()
                && !c.is_ascii_control()
                && !matches!(c, '"' | '\\' | ';' | '/' | '\r' | '\n')
        })
        .take(140)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.to_owned()
    }
}

async fn download_submission_file(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Response {
    let (sub, uploads_dir) = {
        let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
        match store.get_submission(id) {
            Ok(s) => (s, store.uploads_dir().to_path_buf()),
            Err(e) => return err_response(e),
        }
    };
    if sub.file_stored_name.is_empty() {
        return (StatusCode::NOT_FOUND, "no attachment").into_response();
    }
    let path = uploads_dir.join(&sub.file_stored_name);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(_) => return (StatusCode::NOT_FOUND, "attachment missing").into_response(),
    };
    let safe_name = safe_disposition_filename(&sub.file_orig_name);
    let disp_kind = if sub.file_mime.starts_with("image/") || sub.file_mime == "application/pdf" {
        "inline"
    } else {
        "attachment"
    };
    let disp_val = HeaderValue::from_str(&format!("{disp_kind}; filename=\"{safe_name}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"attachment\""));
    let mime_val = HeaderValue::from_str(&sub.file_mime)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime_val)
        .header(header::CONTENT_DISPOSITION, disp_val)
        .header(header::CONTENT_SECURITY_POLICY, "sandbox")
        .body(Body::from(bytes))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "response error").into_response())
}

#[derive(Deserialize)]
struct NewPassword {
    role: Role,
    password: String,
}

async fn get_passwords(State(app): State<AppState>) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .passwords();
    match res {
        Ok(p) => Json(p).into_response(),
        Err(e) => err_response(e),
    }
}

async fn put_password(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<NewPassword>,
) -> Response {
    let store = app.store.lock().unwrap_or_else(|p| p.into_inner());
    let done = store
        .set_password(body.role, &body.password)
        .and_then(|()| {
            if body.role == Role::Admin {
                store.sign_in(&body.password)
            } else {
                Ok(None)
            }
        });
    match done {
        Ok(Some((tok, _))) => (
            [cookie_header(&headers, &tok, SESSION_MAX_AGE)],
            StatusCode::NO_CONTENT,
        )
            .into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiConfigUpdate {
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    clear_key: bool,
}

async fn get_ai_config(State(app): State<AppState>) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_ai_config();
    match res {
        Ok(c) => Json(c).into_response(),
        Err(e) => err_response(e),
    }
}

async fn put_ai_config(State(app): State<AppState>, Json(body): Json<AiConfigUpdate>) -> Response {
    let res = app
        .store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .set_ai_config(
            body.api_key.as_deref(),
            body.model.as_deref(),
            body.clear_key,
        );
    match res {
        Ok(c) => Json(c).into_response(),
        Err(e) => err_response(e),
    }
}

fn static_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ged" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn file_etag(meta: &fs::Metadata) -> Option<String> {
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!(
        "\"{:x}-{:x}-{:x}\"",
        meta.len(),
        mtime.as_secs(),
        mtime.subsec_nanos()
    ))
}

fn etag_matches(req_headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = req_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    raw.split(',').any(|part| {
        let candidate = part.trim();
        candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
    })
}

fn accepts_gzip(req_headers: &HeaderMap) -> bool {
    req_headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|enc| {
            enc.split(',').any(|part| {
                let mut segs = part.split(';');
                let coding = segs.next().unwrap_or("").trim();
                if !coding.eq_ignore_ascii_case("gzip") {
                    return false;
                }
                !segs.any(|p| p.trim().eq_ignore_ascii_case("q=0"))
            })
        })
}

fn cache_policy_for(rel: &str, has_version_query: bool) -> &'static str {
    if has_version_query {
        "private, max-age=31536000, immutable"
    } else if rel.starts_with("docs/") || rel.starts_with("vendor/") {
        "private, max-age=604800, stale-while-revalidate=2592000"
    } else if rel.starts_with("data/") {
        "private, max-age=300, stale-while-revalidate=86400"
    } else {
        "private, no-cache"
    }
}

fn serve_static_file(
    site_dir: &Path,
    rel: &str,
    has_version_query: bool,
    req_headers: &HeaderMap,
) -> Response {
    let clean_rel = rel.trim_start_matches('/');
    let rel_path = if clean_rel.is_empty() {
        Path::new("index.html")
    } else {
        Path::new(clean_rel)
    };
    for comp in rel_path.components() {
        if !matches!(comp, Component::Normal(_)) {
            return (StatusCode::FORBIDDEN, "forbidden").into_response();
        }
    }
    let Ok(base) = fs::canonicalize(site_dir) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "site directory unavailable",
        )
            .into_response();
    };
    let candidate = base.join(rel_path);
    let Ok(resolved) = fs::canonicalize(&candidate) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !resolved.starts_with(&base) || !resolved.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let cache = cache_policy_for(clean_rel, has_version_query);
    let mime = static_mime(&resolved);

    // Zero-CPU precompressed .gz sidecar serving when client accepts gzip and .gz is fresh.
    let mut serve_path = resolved.clone();
    let mut use_gzip = false;
    if accepts_gzip(req_headers) {
        let mut gz_os = resolved.as_os_str().to_os_string();
        gz_os.push(".gz");
        let gz_path = PathBuf::from(gz_os);
        if let (Ok(raw_meta), Ok(gz_meta)) = (fs::metadata(&resolved), fs::metadata(&gz_path))
            && gz_meta.is_file()
            && gz_meta.modified().ok() >= raw_meta.modified().ok()
        {
            serve_path = gz_path;
            use_gzip = true;
        }
    }

    let etag = fs::metadata(&serve_path).ok().and_then(|m| {
        let base_tag = file_etag(&m)?;
        if use_gzip {
            Some(format!("{}-gz\"", base_tag.trim_end_matches('"')))
        } else {
            Some(base_tag)
        }
    });
    if let Some(ref tag) = etag
        && etag_matches(req_headers, tag)
    {
        let mut builder = Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, tag)
            .header(header::CACHE_CONTROL, cache)
            .header(header::VARY, "Cookie, Accept-Encoding");
        if use_gzip {
            builder = builder.header(header::CONTENT_ENCODING, "gzip");
        }
        return builder.body(Body::empty()).unwrap_or_else(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "response error").into_response()
        });
    }
    let Ok(bytes) = fs::read(&serve_path) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "read error").into_response();
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, cache)
        .header(header::VARY, "Cookie, Accept-Encoding");
    if use_gzip {
        builder = builder.header(header::CONTENT_ENCODING, "gzip");
    }
    if let Some(ref tag) = etag {
        builder = builder.header(header::ETAG, tag);
    }
    builder
        .body(Body::from(bytes))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "response error").into_response())
}

async fn serve_index(State(app): State<AppState>, req: Request) -> Response {
    match current_role(&app, req.headers()) {
        Ok(Some(_)) => {
            let has_v = req.uri().query().is_some_and(|q| q.contains("v="));
            serve_static_file(&app.site_dir, "index.html", has_v, req.headers())
        }
        Ok(None) => {
            let admin_set = app
                .store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .passwords()
                .map(|p| p.admin)
                .unwrap_or(false);
            if !admin_set {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    login_page(Some("This archive is not configured yet.")),
                )
                    .into_response()
            } else {
                login_page(None).into_response()
            }
        }
        Err(e) => err_response(e),
    }
}

async fn serve_asset(
    State(app): State<AppState>,
    AxumPath(path): AxumPath<String>,
    req: Request,
) -> Response {
    match current_role(&app, req.headers()) {
        Ok(Some(_)) => {
            let has_v = req.uri().query().is_some_and(|q| q.contains("v="));
            serve_static_file(&app.site_dir, &path, has_v, req.headers())
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "sign in required").into_response(),
        Err(e) => err_response(e),
    }
}

#[tokio::main]
async fn main() {
    let state_dir = PathBuf::from(env("ABTREE_STATE"));
    let site_dir = PathBuf::from(env("ABTREE_SITE_DIR"));
    let store = Store::open(&state_dir).unwrap_or_else(|e| panic!("store open: {e:?}"));
    let chat = Arc::new(ChatEngine::new(&site_dir));
    let app = AppState {
        store: Arc::new(Mutex::new(store)),
        site_dir: Arc::new(site_dir),
        chat,
        login_limiter: Arc::new(LoginLimiter::new()),
    };

    let family_api = Router::new()
        .route("/api/me", get(api_me))
        .route("/api/contribute", post(create_submission))
        .route("/api/chat", post(api_chat))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + 1024 * 1024))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_family));

    let admin_api = Router::new()
        .route("/api/submissions", get(list_submissions))
        .route(
            "/api/submissions/{id}",
            patch(patch_submission).delete(delete_submission),
        )
        .route("/api/submissions/{id}/file", get(download_submission_file))
        .route("/api/password", get(get_passwords).put(put_password))
        .route("/api/ai-config", get(get_ai_config).put(put_ai_config))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_admin));

    let routes = Router::new()
        .merge(family_api)
        .merge(admin_api)
        .route("/login", get(get_login).post(sign_in))
        .route("/logout", post(sign_out))
        .route("/review", get(review_page))
        .route("/", get(serve_index))
        .route("/{*path}", get(serve_asset))
        .layer(middleware::from_fn(security_headers))
        .with_state(app);

    let listen = env("ABTREE_LISTEN");
    let socket = tokio::net::TcpListener::bind(&listen)
        .await
        .unwrap_or_else(|e| panic!("{listen}: {e}"));
    axum::serve(socket, routes).await.expect("serve");
}

#[cfg(test)]
mod upload_security_tests {
    use super::{
        forwarded_prefix, is_tailnet_direct, safe_disposition_filename, verify_upload_bytes,
    };
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn accepts_valid_headers_and_rejects_spoofed_or_scripted_files() {
        assert!(verify_upload_bytes("jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0x00]).is_ok());
        assert!(verify_upload_bytes("jpg", b"MZ\x90\x00not-a-jpeg").is_err());
        assert!(
            verify_upload_bytes("png", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).is_ok()
        );
        assert!(verify_upload_bytes("png", b"<html><script>alert(1)</script></html>").is_err());
        assert!(verify_upload_bytes("heic", b"\x00\x00\x00\x18ftypheic\x00\x00").is_ok());
        assert!(
            verify_upload_bytes("pdf", b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj").is_ok()
        );
        assert!(
            verify_upload_bytes("pdf", b"%PDF-1.7\n<< /OpenAction << /S /JavaScript >> >>")
                .is_err()
        );
        assert!(verify_upload_bytes("txt", b"Family archive notes").is_ok());
        assert!(verify_upload_bytes("txt", b"<script>alert(1)</script>").is_err());
    }

    #[test]
    fn validates_forwarded_prefix_and_disposition_filename() {
        let mut h = HeaderMap::new();
        assert_eq!(forwarded_prefix(&h), "");
        assert!(is_tailnet_direct(&h));

        h.insert("x-forwarded-prefix", HeaderValue::from_static("/abtree"));
        assert_eq!(forwarded_prefix(&h), "/abtree");
        assert!(!is_tailnet_direct(&h));

        for bad in ["//evil.com", "/a/b", "/abtree;path=/", "/ab tree", "abtree"] {
            h.insert("x-forwarded-prefix", HeaderValue::from_str(bad).unwrap());
            assert_eq!(forwarded_prefix(&h), "", "should reject {bad}");
            assert!(!is_tailnet_direct(&h));
        }

        assert_eq!(
            safe_disposition_filename("photo_1961.jpg"),
            "photo_1961.jpg"
        );
        assert_eq!(safe_disposition_filename("bad\";\r\n日本語.pdf"), "bad.pdf");
        assert_eq!(safe_disposition_filename("日本語"), "attachment");
    }

    #[test]
    fn static_files_emit_etag_and_revalidate_with_304() {
        use super::serve_static_file;
        use axum::http::{StatusCode, header};

        let dir = std::env::temp_dir().join(format!("abtree-etag-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("docs/thumbs")).unwrap();
        std::fs::write(dir.join("index.html"), b"<!doctype html>").unwrap();
        std::fs::write(dir.join("data/tree-core.json"), b"{\"ok\":true}").unwrap();
        std::fs::write(dir.join("data/tree-core.json.gz"), b"fake-gz-bytes").unwrap();
        std::fs::write(dir.join("docs/thumbs/sample.jpg"), b"jpg").unwrap();

        let empty = HeaderMap::new();
        let idx_resp = serve_static_file(&dir, "index.html", false, &empty);
        assert_eq!(
            idx_resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "private, no-cache"
        );
        let thumb_resp = serve_static_file(&dir, "docs/thumbs/sample.jpg", false, &empty);
        assert_eq!(
            thumb_resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "private, max-age=604800, stale-while-revalidate=2592000"
        );

        let resp = serve_static_file(&dir, "data/tree-core.json", false, &empty);
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "private, max-age=300, stale-while-revalidate=86400"
        );
        assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());
        let etag = resp
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        // Precompressed .gz sidecar served when client sends Accept-Encoding: gzip
        let mut gz_hdrs = HeaderMap::new();
        gz_hdrs.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br, gzip"),
        );
        let gz_resp = serve_static_file(&dir, "data/tree-core.json", false, &gz_hdrs);
        assert_eq!(gz_resp.status(), StatusCode::OK);
        assert_eq!(
            gz_resp.headers().get(header::CONTENT_ENCODING).unwrap(),
            "gzip"
        );
        assert_eq!(
            gz_resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json; charset=utf-8"
        );
        let gz_etag = gz_resp
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(gz_etag.ends_with("-gz\""));
        gz_hdrs.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&gz_etag).unwrap(),
        );
        assert_eq!(
            serve_static_file(&dir, "data/tree-core.json", false, &gz_hdrs).status(),
            StatusCode::NOT_MODIFIED
        );

        // Matching strong ETag -> 304 Not Modified
        let mut cond = HeaderMap::new();
        cond.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        let resp304 = serve_static_file(&dir, "data/tree-core.json", false, &cond);
        assert_eq!(resp304.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(resp304.headers().get(header::ETAG).unwrap(), etag.as_str());

        // Matching weak ETag in comma-separated list -> 304 Not Modified
        let mut weak = HeaderMap::new();
        weak.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&format!("\"stale\", W/{etag}")).unwrap(),
        );
        assert_eq!(
            serve_static_file(&dir, "data/tree-core.json", false, &weak).status(),
            StatusCode::NOT_MODIFIED
        );

        // Stale ETag -> 200 OK
        let mut stale = HeaderMap::new();
        stale.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"other\""));
        assert_eq!(
            serve_static_file(&dir, "data/tree-core.json", false, &stale).status(),
            StatusCode::OK
        );

        // Versioned query keeps immutable cache header
        let versioned = serve_static_file(&dir, "data/tree-core.json", true, &empty);
        assert_eq!(
            versioned.headers().get(header::CACHE_CONTROL).unwrap(),
            "private, max-age=31536000, immutable"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
