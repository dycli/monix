//! Unified News, Newsletters, Feeds & Situation Monitor at `https://news.su.is`.
//!
//! Environment:
//! - `NEWS_LISTEN`: loopback HTTP address (default `127.0.0.1:8990`).
//! - `NEWS_MCP_LISTEN`: optional loopback MCP address (e.g. `127.0.0.1:8992`).
//! - `NEWS_STATE`: directory for `news.db` (default `/var/lib/news`).
//! - `NEWS_DECISIONS_SOCKET`: optional Unix socket for key-proxy Gemini Decisions scoring.

mod decisions;
mod ingest;
mod mcp;
mod situation;
mod store;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{delete, get, patch, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use ingest::{
    discover_feed, estimate_reading_mins, fetch_and_extract_article, html_to_plain_text,
    http_agent, is_opt_in_confirmation, normalize_url, parse_opml_sources, poll_source,
    sanitize_html, truncate_chars,
};
use store::{ItemFilter, NewItem, NewSource, SourcePatch, Store, hash_guid};

const INDEX_HTML: &str = include_str!("ui.html");
const APP_CSS: &str = include_str!("app.css");
const APP_JS: &str = include_str!("app.js");

pub struct App {
    pub db_path: PathBuf,
    decisions_socket: Option<PathBuf>,
    poll_lock: Mutex<()>,
    telemetry_lock: Mutex<()>,
    score_lock: Mutex<()>,
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default.to_owned())
}

#[tokio::main]
async fn main() {
    let listen = env_or("NEWS_LISTEN", "127.0.0.1:8990");
    let state_dir = PathBuf::from(env_or("NEWS_STATE", "/var/lib/news"));
    let db_path = state_dir.join("news.db");

    let decisions_socket = std::env::var("NEWS_DECISIONS_SOCKET")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    // Initialize schema & starter sources/watches synchronously before serving
    Store::init(&db_path).expect("failed to initialize news.db");

    let app = Arc::new(App {
        db_path,
        decisions_socket,
        poll_lock: Mutex::new(()),
        telemetry_lock: Mutex::new(()),
        score_lock: Mutex::new(()),
    });

    // Background feed poller: runs immediately at boot, then every 5 minutes
    {
        let bg = Arc::clone(&app);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(300));
            loop {
                ticker.tick().await;
                let _ = run_poll_cycle(&bg, false).await;
                let scorer = Arc::clone(&bg);
                tokio::spawn(async move {
                    run_scoring_cycle(&scorer).await;
                });
            }
        });
    }

    // Background Situation Monitor telemetry poller: runs immediately, then every 10 minutes
    {
        let bg = Arc::clone(&app);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(600));
            loop {
                ticker.tick().await;
                run_telemetry_cycle(&bg).await;
            }
        });
    }

    // Optional MCP server on separate loopback port
    if let Ok(mcp_addr) = std::env::var("NEWS_MCP_LISTEN")
        && !mcp_addr.trim().is_empty()
    {
        let mcp_app = Arc::clone(&app);
        tokio::spawn(async move {
            let router = Router::new()
                .route("/mcp", post(mcp::post))
                .with_state(mcp_app);
            let listener = tokio::net::TcpListener::bind(&mcp_addr)
                .await
                .unwrap_or_else(|e| panic!("bind NEWS_MCP_LISTEN {mcp_addr}: {e}"));
            axum::serve(listener, router).await.expect("mcp serve");
        });
    }

    let router = Router::new()
        .route("/", get(serve_index))
        .route("/app.css", get(serve_css))
        .route("/app.js", get(serve_js))
        .route("/healthz", get(healthz))
        .route("/api/bootstrap", get(api_bootstrap))
        .route("/api/situation", get(api_situation))
        .route("/api/items", get(api_list_items))
        .route("/api/items/mark-read", post(api_mark_read))
        .route("/api/items/{id}", get(api_get_item))
        .route("/api/items/{id}/state", patch(api_update_item_state))
        .route("/api/items/{id}/fetch-full", post(api_fetch_full_item))
        .route("/api/sources", get(api_list_sources).post(api_add_source))
        .route("/api/sources/discover", post(api_discover_source))
        .route("/api/sources/refresh", post(api_refresh_all))
        .route(
            "/api/sources/{id}",
            patch(api_update_source).delete(api_delete_source),
        )
        .route("/api/save-url", post(api_save_url))
        .route("/api/watches", get(api_list_watches).post(api_upsert_watch))
        .route("/api/watches/{id}", delete(api_delete_watch))
        .route(
            "/api/highlights",
            get(api_list_highlights).post(api_add_highlight),
        )
        .route("/api/highlights/{id}", delete(api_delete_highlight))
        .route("/api/opml/export", get(api_opml_export))
        .route("/api/opml/import", post(api_opml_import))
        .route("/api/ingest/email", post(api_ingest_email))
        .route("/api/ingest/briefing", post(api_ingest_briefing))
        .with_state(app);

    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .unwrap_or_else(|e| panic!("bind {listen}: {e}"));
    axum::serve(listener, router).await.expect("http serve");
}

async fn run_poll_cycle(app: &Arc<App>, force: bool) -> (usize, usize) {
    let Ok(_guard) = app.poll_lock.try_lock() else {
        return (0, 0);
    };
    let db_path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let Ok(store) = Store::open(&db_path) else {
            return (0, 0);
        };
        let Ok(sources) = store.due_sources(force) else {
            return (0, 0);
        };
        let watches = store.active_watches().unwrap_or_default();
        let agent = http_agent();
        let mut polled = 0usize;
        let mut inserted = 0usize;

        for source in sources {
            polled += 1;
            match poll_source(&agent, &source) {
                Ok(outcome) => {
                    if !outcome.not_modified {
                        for item in outcome.items {
                            if let Ok((_, true)) = store.upsert_item_with_watches(&item, &watches) {
                                inserted += 1;
                            }
                        }
                    }
                    let _ = store.record_fetch_status(
                        source.id,
                        outcome.etag.as_deref(),
                        outcome.last_modified.as_deref(),
                        None,
                    );
                }
                Err(err) => {
                    let _ = store.record_fetch_status(source.id, None, None, Some(&err));
                }
            }
        }
        let _ = store.expire_old_wire_items();
        (polled, inserted)
    })
    .await
    .unwrap_or((0, 0))
}

async fn run_telemetry_cycle(app: &Arc<App>) {
    let Ok(_guard) = app.telemetry_lock.try_lock() else {
        return;
    };
    let db_path = app.db_path.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(store) = Store::open(&db_path) {
            let agent = http_agent();
            situation::refresh_all_telemetry(&agent, &store);
        }
    })
    .await;
}

async fn run_scoring_cycle(app: &Arc<App>) {
    let Some(socket_path) = app.decisions_socket.clone() else {
        return;
    };
    let Ok(_guard) = app.score_lock.try_lock() else {
        return;
    };
    let db_path = app.db_path.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let Ok(store) = Store::open(&db_path) else {
            return;
        };
        let Ok(candidates) = store.unscored_recent_items(25) else {
            return;
        };
        for item in candidates {
            match decisions::score_item(&socket_path, &item) {
                Ok(score) => {
                    let _ = store.upsert_item_score(item.id, &score);
                }
                Err(err) => {
                    eprintln!("news: decisions scoring skipped: {err}");
                    break;
                }
            }
        }
    })
    .await;
}

async fn serve_index() -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-cache")], Html(INDEX_HTML))
}

async fn serve_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        APP_CSS,
    )
}

async fn serve_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        APP_JS,
    )
}

async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, "ok")
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn api_bootstrap(State(app): State<Arc<App>>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        Ok(json!({
            "counts": store.counts().map_err(|e| e.to_string())?,
            "sources": store.list_sources().map_err(|e| e.to_string())?,
            "watches": store.list_watches().map_err(|e| e.to_string())?,
        }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_situation(State(app): State<Arc<App>>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let counts = store.counts().map_err(|e| e.to_string())?;
        let clusters = store.developing_clusters().map_err(|e| e.to_string())?;
        let watches = store.list_watches().map_err(|e| e.to_string())?;
        let telemetry = store.get_all_telemetry().map_err(|e| e.to_string())?;
        let wire = store
            .list_items(&ItemFilter {
                kind: Some("wire".into()),
                limit: Some(20),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let newsletters = store
            .list_items(&ItemFilter {
                kind: Some("newsletter".into()),
                limit: Some(12),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let briefings = store
            .list_items(&ItemFilter {
                kind: Some("briefing".into()),
                limit: Some(5),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let confirmations = store
            .list_items(&ItemFilter {
                view: Some("confirmations".into()),
                unread_only: Some(true),
                limit: Some(10),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let by_category = store.top_by_category(8).map_err(|e| e.to_string())?;
        Ok(json!({
            "counts": counts,
            "clusters": clusters,
            "watches": watches,
            "telemetry": telemetry,
            "wire": wire,
            "newsletters": newsletters,
            "briefings": briefings,
            "confirmations": confirmations,
            "by_category": by_category,
        }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_list_items(State(app): State<Arc<App>>, Query(filter): Query<ItemFilter>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let items = store.list_items(&filter).map_err(|e| e.to_string())?;
        Ok(json!({ "items": items }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_get_item(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Option<store::ItemDetail>, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.get_item(id).map_err(|e| e.to_string())
    })
    .await
    {
        Ok(Ok(Some(item))) => Json(item).into_response(),
        Ok(Ok(None)) => err_resp(StatusCode::NOT_FOUND, "item not found"),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ItemStatePatch {
    is_read: Option<bool>,
    is_starred: Option<bool>,
    is_archived: Option<bool>,
    read_progress: Option<f64>,
}

async fn api_update_item_state(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    Json(body): Json<ItemStatePatch>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store
            .update_item_state(
                id,
                body.is_read,
                body.is_starred,
                body.is_archived,
                body.read_progress,
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "counts": store.counts().map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_fetch_full_item(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<store::ItemDetail, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let item = store
            .get_item(id)
            .map_err(|e| e.to_string())?
            .ok_or("item not found")?;
        if item.summary.url.is_empty() {
            return Err("item has no source URL".to_owned());
        }
        let agent = http_agent();
        let art = fetch_and_extract_article(&agent, &item.summary.url)?;
        store
            .update_item_full_content(
                id,
                &art.content_html,
                &art.content_text,
                Some(&art.image_url),
                art.reading_mins,
            )
            .map_err(|e| e.to_string())?;
        store
            .get_item(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "item disappeared".to_owned())
    })
    .await
    {
        Ok(Ok(item)) => Json(item).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct MarkReadReq {
    kind: Option<String>,
    category: Option<String>,
    source_id: Option<i64>,
    watch_id: Option<i64>,
    older_than_hours: Option<i64>,
}

async fn api_mark_read(State(app): State<Arc<App>>, Json(body): Json<MarkReadReq>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let updated = store
            .mark_read_scope(
                body.kind.as_deref(),
                body.category.as_deref(),
                body.source_id,
                body.watch_id,
                body.older_than_hours,
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({ "updated": updated, "counts": store.counts().map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_list_sources(State(app): State<Arc<App>>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        Ok(json!({ "sources": store.list_sources().map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct DiscoverReq {
    url: String,
}

async fn api_discover_source(Json(body): Json<DiscoverReq>) -> Response {
    match tokio::task::spawn_blocking(move || {
        let agent = http_agent();
        discover_feed(&agent, &body.url)
    })
    .await
    {
        Ok(Ok(d)) => Json(d).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct AddSourceReq {
    url: String,
    title: Option<String>,
    site_url: Option<String>,
    description: Option<String>,
    kind: Option<String>,
    category: Option<String>,
    poll_minutes: Option<i64>,
    auto_expire_days: Option<i64>,
}

async fn api_add_source(State(app): State<Arc<App>>, Json(body): Json<AddSourceReq>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let agent = http_agent();
        let discovered = discover_feed(&agent, &body.url)?;
        let kind = body
            .kind
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| discovered.suggested_kind.clone());
        let poll_minutes = body
            .poll_minutes
            .unwrap_or_else(|| if kind == "wire" { 15 } else { 30 });
        let auto_expire_days = body
            .auto_expire_days
            .unwrap_or_else(|| if kind == "wire" { 7 } else { 0 });
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let id = store
            .add_source(&NewSource {
                title: body
                    .title
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(discovered.title),
                url: discovered.feed_url,
                site_url: body.site_url.unwrap_or(discovered.site_url),
                description: body.description.unwrap_or(discovered.description),
                kind,
                category: body
                    .category
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "General".to_owned()),
                poll_minutes,
                auto_expire_days,
                priority: 1,
            })
            .map_err(|e| e.to_string())?;

        let mut inserted = 0usize;
        let watches = store.active_watches().unwrap_or_default();
        if let Some(src) = store.get_source(id).map_err(|e| e.to_string())?
            && let Ok(outcome) = poll_source(&agent, &src)
        {
            for item in outcome.items {
                if let Ok((_, true)) = store.upsert_item_with_watches(&item, &watches) {
                    inserted += 1;
                }
            }
            let _ = store.record_fetch_status(
                src.id,
                outcome.etag.as_deref(),
                outcome.last_modified.as_deref(),
                None,
            );
        }

        Ok(json!({ "id": id, "inserted": inserted }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_update_source(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    Json(body): Json<SourcePatch>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.update_source(id, &body).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_delete_source(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.delete_source(id).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_refresh_all(State(app): State<Arc<App>>) -> Response {
    let (polled, inserted) = run_poll_cycle(&app, true).await;
    run_telemetry_cycle(&app).await;
    Json(json!({ "polled": polled, "inserted": inserted })).into_response()
}

#[derive(Deserialize)]
struct SaveUrlReq {
    url: String,
}

async fn api_save_url(State(app): State<Arc<App>>, Json(body): Json<SaveUrlReq>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let clean_url = normalize_url(&body.url)?;
        let agent = http_agent();
        let art = fetch_and_extract_article(&agent, &clean_url)?;
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let sid = store
            .ensure_virtual_source("clip://saved", "Saved Links", "saved", "Saved")
            .map_err(|e| e.to_string())?;
        let (id, inserted) = store
            .upsert_item(&NewItem {
                source_id: sid,
                guid: clean_url.clone(),
                url: clean_url,
                title: art.title.clone(),
                author: art.author,
                summary: art.summary,
                content_html: art.content_html,
                content_text: art.content_text,
                image_url: art.image_url,
                media_url: String::new(),
                published_at: Utc::now().to_rfc3339(),
                reading_mins: art.reading_mins,
                item_kind: "saved".to_owned(),
            })
            .map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "inserted": inserted, "title": art.title }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_list_watches(State(app): State<Arc<App>>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        Ok(json!({ "watches": store.list_watches().map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct UpsertWatchReq {
    id: Option<i64>,
    name: String,
    terms: String,
    color: Option<String>,
    enabled: Option<bool>,
}

async fn api_upsert_watch(
    State(app): State<Arc<App>>,
    Json(body): Json<UpsertWatchReq>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let id = store
            .upsert_watch(
                body.id,
                body.name.trim(),
                body.terms.trim(),
                body.color.as_deref().unwrap_or("#b0482a"),
                body.enabled.unwrap_or(true),
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "watches": store.list_watches().map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_delete_watch(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.delete_watch(id).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct HighlightQuery {
    item_id: Option<i64>,
}

async fn api_list_highlights(
    State(app): State<Arc<App>>,
    Query(q): Query<HighlightQuery>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        Ok(json!({ "highlights": store.list_highlights(q.item_id).map_err(|e| e.to_string())? }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct AddHighlightReq {
    item_id: i64,
    quote: String,
    note: Option<String>,
}

async fn api_add_highlight(
    State(app): State<Arc<App>>,
    Json(body): Json<AddHighlightReq>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        if body.quote.trim().is_empty() {
            return Err("quote cannot be empty".to_owned());
        }
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let id = store
            .add_highlight(
                body.item_id,
                body.quote.trim(),
                body.note.as_deref().unwrap_or("").trim(),
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({ "id": id }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_delete_highlight(State(app): State<Arc<App>>, Path(id): Path<i64>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.delete_highlight(id).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_opml_export(State(app): State<Arc<App>>) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<String, String> {
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        store.export_opml().map_err(|e| e.to_string())
    })
    .await
    {
        Ok(Ok(xml)) => (
            [
                (header::CONTENT_TYPE, "application/xml; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"news-su-is.opml\"",
                ),
            ],
            xml,
        )
            .into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct OpmlImportReq {
    xml: String,
}

async fn api_opml_import(State(app): State<Arc<App>>, Json(body): Json<OpmlImportReq>) -> Response {
    let db = app.db_path.clone();
    let app_clone = Arc::clone(&app);
    let res = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let list = parse_opml_sources(&body.xml);
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let mut added = 0usize;
        for src in list {
            if store.add_source(&src).is_ok() {
                added += 1;
            }
        }
        Ok(added)
    })
    .await;

    match res {
        Ok(Ok(added)) => {
            tokio::spawn(async move {
                let _ = run_poll_cycle(&app_clone, false).await;
            });
            Json(json!({ "imported": added })).into_response()
        }
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct IngestEmailReq {
    from_name: Option<String>,
    from_email: String,
    subject: String,
    html: Option<String>,
    text: Option<String>,
    message_id: Option<String>,
    date: Option<String>,
    category: Option<String>,
}

async fn api_ingest_email(
    State(app): State<Arc<App>>,
    Json(body): Json<IngestEmailReq>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let from_email = body.from_email.trim().to_lowercase();
        if from_email.is_empty() {
            return Err("from_email is required".to_owned());
        }
        let from_name = body
            .from_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&from_email)
            .to_owned();
        let subject = body.subject.trim();
        let raw_html = body.html.as_deref().unwrap_or("");
        let raw_text = body.text.as_deref().unwrap_or("");
        let html_in = if !raw_html.trim().is_empty() {
            raw_html.to_owned()
        } else {
            format!("<pre>{}</pre>", raw_text.replace('<', "&lt;"))
        };
        let clean = sanitize_html(&html_in, "");
        let plain = if !raw_text.trim().is_empty() {
            raw_text.to_owned()
        } else {
            html_to_plain_text(&clean)
        };
        let confirm = is_opt_in_confirmation(subject, &plain);
        let published_at = body.date.unwrap_or_else(|| Utc::now().to_rfc3339());
        let guid = body
            .message_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hash_guid(&[&from_email, subject, &published_at]));

        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let sid = store
            .ensure_virtual_source(
                &format!("mailto:{from_email}"),
                &from_name,
                "newsletter",
                body.category.as_deref().unwrap_or("Newsletters"),
            )
            .map_err(|e| e.to_string())?;
        let (id, inserted) = store
            .upsert_item(&NewItem {
                source_id: sid,
                guid,
                url: String::new(),
                title: subject.to_owned(),
                author: from_name,
                summary: truncate_chars(&plain, 280),
                content_html: clean,
                content_text: plain.clone(),
                image_url: String::new(),
                media_url: String::new(),
                published_at,
                reading_mins: estimate_reading_mins(&plain),
                item_kind: if confirm {
                    "confirmation"
                } else {
                    "newsletter"
                }
                .to_owned(),
            })
            .map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "inserted": inserted, "confirmation": confirm }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct IngestBriefingReq {
    title: String,
    body_html: String,
    author: Option<String>,
}

async fn api_ingest_briefing(
    State(app): State<Arc<App>>,
    Json(body): Json<IngestBriefingReq>,
) -> Response {
    let db = app.db_path.clone();
    match tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let clean = sanitize_html(&body.body_html, "");
        let plain = html_to_plain_text(&clean);
        let now = Utc::now().to_rfc3339();
        let store = Store::open(&db).map_err(|e| e.to_string())?;
        let sid = store
            .ensure_virtual_source(
                "briefing://desk",
                "Situation Briefings",
                "briefing",
                "Briefings",
            )
            .map_err(|e| e.to_string())?;
        let (id, _) = store
            .upsert_item(&NewItem {
                source_id: sid,
                guid: hash_guid(&["briefing", &body.title, &now]),
                url: String::new(),
                title: body.title,
                author: body.author.unwrap_or_else(|| "Situation Desk".to_owned()),
                summary: truncate_chars(&plain, 280),
                content_html: clean,
                content_text: plain.clone(),
                image_url: String::new(),
                media_url: String::new(),
                published_at: now,
                reading_mins: estimate_reading_mins(&plain),
                item_kind: "briefing".to_owned(),
            })
            .map_err(|e| e.to_string())?;
        Ok(json!({ "id": id }))
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
