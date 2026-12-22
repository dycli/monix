//! Personal adaptive Socratic learning studio (`https://learn.su.is`):
//! bespoke AI-authored interactive stages, morphing floating Tutor orb,
//! instant sandboxed local code execution with inline annotations & prediction
//! gates, FSRS-6 spaced repetition, local Hex voice STT, and a standalone
//! subscription-backed `learn tutor` daemon (zero `libri-core` dependency).

mod fsrs;
mod mcp;
mod runner;
mod seed;
mod store;
mod tutor_client;
mod tutor_daemon;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as RoutePath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post, put};
use futures_util::stream::Stream;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::store::{RubricCriterion, Store, UpsertCardInput, UpsertItemInput};
use crate::tutor_client::TutorClient;

const UI_HTML: &str = include_str!("ui.html");
const DEMO_HTML: &str = include_str!("demo.html");

pub struct App {
    pub state_dir: PathBuf,
    pub tutor: TutorClient,
    pub updates_tx: broadcast::Sender<String>,
}

impl App {
    pub fn notify_workspace(&self, reason: &str) {
        let _ = self.updates_tx.send(reason.to_string());
    }
}

#[tokio::main]
async fn main() {
    if env::args().nth(1).as_deref() == Some("tutor") {
        if let Err(e) = tutor_daemon::run().await {
            eprintln!("learn tutor error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let listen = env::var("LEARN_LISTEN").unwrap_or_else(|_| "127.0.0.1:8994".into());
    let mcp_listen = env::var("LEARN_MCP_LISTEN").unwrap_or_else(|_| "127.0.0.1:8995".into());
    let state_dir =
        PathBuf::from(env::var("LEARN_STATE").unwrap_or_else(|_| "/var/lib/learn".into()));
    let tutor_socket = PathBuf::from(
        env::var("LEARN_TUTOR_SOCKET").unwrap_or_else(|_| "/run/learn-tutor/tutor.sock".into()),
    );
    let hex_speech_socket = PathBuf::from(
        env::var("LEARN_HEX_SPEECH_SOCKET").unwrap_or_else(|_| "/run/hex-speech/api.sock".into()),
    );

    {
        let store = Store::init(&state_dir).expect("open learn sqlite");
        seed::seed_if_empty(&store).expect("seed learn curriculum");
        seed::seed_cards_if_empty(&store).expect("seed d286 starter deck");
    }

    let (updates_tx, _) = broadcast::channel(64);
    let app = Arc::new(App {
        state_dir,
        tutor: TutorClient::new(tutor_socket, hex_speech_socket),
        updates_tx,
    });

    let web_router = Router::new()
        .route("/", get(serve_ui))
        .route("/demo", get(serve_demo))
        .route("/manifest.webmanifest", get(serve_manifest))
        .route("/health", get(health))
        .route("/api/workspace", get(api_workspace))
        .route("/api/events", get(api_workspace_events))
        .route("/api/focus", post(api_focus))
        .route("/api/items", post(api_upsert_item))
        .route("/api/items/{id}/draft", put(api_save_draft))
        .route("/api/items/{id}/reset", post(api_reset_draft))
        .route("/api/items/{id}/run", post(api_run_item))
        .route("/api/items/{id}/rubric", put(api_save_rubric))
        .route("/api/courses/{code}/status", put(api_course_status))
        .route(
            "/api/courses/{code}/target-date",
            put(api_course_target_date),
        )
        .route("/api/cards", get(api_list_cards).post(api_upsert_card))
        .route("/api/cards/undo", post(api_undo_review))
        .route("/api/cards/focus", post(api_focus_card))
        .route("/api/cards/{id}", delete(api_delete_card))
        .route("/api/cards/{id}/suspend", put(api_suspend_card))
        .route("/api/cards/{id}/review", post(api_review_card))
        .route("/api/settings/retention", put(api_set_retention))
        .route("/api/settings/presence", put(api_set_presence))
        .route("/api/stage/event", post(api_stage_event))
        .route("/api/stage/clear", post(api_stage_clear))
        .route("/api/annotations/clear", post(api_annotations_clear))
        .route("/api/gate/answer", post(api_gate_answer))
        .route("/api/blocks/clear", post(api_blocks_clear))
        .route("/api/blocks/from-item/{slug}", post(api_block_from_item))
        .route("/api/blocks/{id}/answer", post(api_block_answer))
        .route("/api/blocks/{id}/draft", put(api_block_draft))
        .route("/api/blocks/{id}/run", post(api_block_run))
        .route(
            "/api/voice",
            post(api_voice).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/tutor/state", get(api_tutor_state))
        .route("/api/tutor/events", get(api_tutor_events))
        .route("/api/tutor/send", post(api_tutor_send))
        .route("/api/tutor/interrupt", post(api_tutor_interrupt))
        .route("/api/tutor/config", post(api_tutor_config))
        .with_state(app.clone());

    let mcp_router = Router::new()
        .route("/mcp", post(mcp::post))
        .route("/health", get(health))
        .with_state(app);

    let web_listener = tokio::net::TcpListener::bind(&listen)
        .await
        .unwrap_or_else(|e| panic!("bind {listen}: {e}"));
    let mcp_listener = tokio::net::TcpListener::bind(&mcp_listen)
        .await
        .unwrap_or_else(|e| panic!("bind {mcp_listen}: {e}"));

    eprintln!("learn listening on http://{listen} (mcp http://{mcp_listen}/mcp)");
    let web_srv = axum::serve(web_listener, web_router);
    let mcp_srv = axum::serve(mcp_listener, mcp_router);
    tokio::try_join!(web_srv, mcp_srv).expect("serve learn");
}

async fn serve_ui() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        UI_HTML,
    )
        .into_response()
}

async fn serve_demo() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        DEMO_HTML,
    )
        .into_response()
}

async fn serve_manifest() -> Response {
    let manifest = json!({
        "name": "Learn Studio",
        "short_name": "Learn",
        "start_url": "/",
        "display": "standalone",
        "background_color": "#ece3d4",
        "theme_color": "#2b2620"
    });
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/manifest+json",
        )],
        manifest.to_string(),
    )
        .into_response()
}

async fn health(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "tutor_connected": app.tutor.is_connected(),
        "voice_available": app.tutor.voice_available(),
    }))
}

async fn api_workspace(State(app): State<Arc<App>>) -> Response {
    let state_dir = app.state_dir.clone();
    match tokio::task::spawn_blocking(move || Store::open(&state_dir)?.snapshot()).await {
        Ok(Ok(snap)) => Json(snap).into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_workspace_events(
    State(app): State<Arc<App>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut rx = app.updates_tx.subscribe();
    let stream = async_stream(move |tx| async move {
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                res = rx.recv() => match res {
                    Ok(reason) => {
                        let payload = json!({ "reason": reason }).to_string();
                        if tx
                            .send(Ok(Event::default().event("workspace").data(payload)))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let payload = json!({ "reason": "resync" }).to_string();
                        if tx
                            .send(Ok(Event::default().event("workspace").data(payload)))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}

fn async_stream<F, Fut>(f: F) -> impl Stream<Item = Result<Event, Infallible>>
where
    F: FnOnce(tokio::sync::mpsc::Sender<Result<Event, Infallible>>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    tokio::spawn(f(tx));
    futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx))
}

#[derive(Deserialize)]
struct FocusReq {
    track: Option<String>,
    course: Option<String>,
    item: Option<String>,
    coach_note: Option<String>,
    tutor_session_id: Option<String>,
}

async fn api_focus(State(app): State<Arc<App>>, Json(req): Json<FocusReq>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        if let Some(ref t) = req.track
            && !t.is_empty()
        {
            store.set_kv("active_track", t)?;
        }
        if let Some(ref c) = req.course
            && !c.is_empty()
        {
            store.set_kv("active_course", c)?;
        }
        if let Some(ref i) = req.item
            && !i.is_empty()
        {
            store.set_kv("active_item", i)?;
        }
        if let Some(ref note) = req.coach_note {
            store.set_kv("coach_note", note)?;
        }
        if let Some(ref sid) = req.tutor_session_id {
            store.set_kv("tutor_session_id", sid)?;
        }
        store.snapshot()
    })
    .await;
    match res {
        Ok(Ok(snap)) => {
            app.notify_workspace("focus");
            Json(snap).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_upsert_item(
    State(app): State<Arc<App>>,
    Json(req): Json<UpsertItemInput>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let item = store.upsert_item(&req)?;
        store.mirror_item_files_to_disk(item.id)?;
        Ok::<_, String>(item)
    })
    .await;
    match res {
        Ok(Ok(item)) => {
            app.notify_workspace("item");
            Json(json!({ "ok": true, "item": item })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SaveDraftReq {
    filename: String,
    content: String,
}

async fn api_save_draft(
    State(app): State<Arc<App>>,
    RoutePath(item_id): RoutePath<i64>,
    Json(req): Json<SaveDraftReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        store.save_draft(item_id, &req.filename, &req.content)
    })
    .await;
    match res {
        Ok(Ok(())) => Json(json!({ "ok": true })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ResetDraftReq {
    filename: String,
}

async fn api_reset_draft(
    State(app): State<Arc<App>>,
    RoutePath(item_id): RoutePath<i64>,
    Json(req): Json<ResetDraftReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        store.reset_draft(item_id, &req.filename)?;
        store.snapshot()
    })
    .await;
    match res {
        Ok(Ok(snap)) => Json(snap).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct RunItemReq {
    mode: Option<String>,
    stdin: Option<String>,
    files: Option<BTreeMap<String, String>>,
}

async fn api_run_item(
    State(app): State<Arc<App>>,
    RoutePath(item_id): RoutePath<i64>,
    Json(req): Json<RunItemReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let mode = req.mode.unwrap_or_else(|| "test".into());
    let stdin = req.stdin.unwrap_or_default();
    let incoming_files = req.files;

    let loaded = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let item = store
            .get_item(item_id)?
            .ok_or_else(|| format!("item not found: {item_id}"))?;
        if let Some(map) = incoming_files {
            for f in &item.files {
                if f.editable
                    && let Some(content) = map.get(&f.name)
                {
                    store.save_draft(item.id, &f.name, content)?;
                }
            }
        }
        let files = store.merged_files(&item)?;
        Ok::<_, String>((item, files))
    })
    .await;

    let (item, files) = match loaded {
        Ok(Ok(pair)) => pair,
        Ok(Err(e)) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let outcome = runner::execute(
        &item.language,
        &item.main_class,
        &files,
        &mode,
        &stdin,
        &item.tests,
    )
    .await;

    let state_dir2 = app.state_dir.clone();
    let item_slug = item.slug.clone();
    let item_title = item.title.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir2)?;
        let record = store.record_run(
            item.id,
            &outcome.mode,
            outcome.ok,
            outcome.duration_ms,
            &outcome.summary,
            &outcome.output,
        )?;
        let item_after = store.get_item(item.id)?;
        let kind = if record.ok { "run_passed" } else { "run_failed" };
        let _ = store.log_event(
            kind,
            &format!("{item_slug} ({}): {}", record.mode, record.summary),
            &json!({ "item": item_slug, "mode": record.mode, "ok": record.ok, "summary": record.summary }),
        );
        let presence = store.get_presence();
        let recent = store.recent_events(4).unwrap_or_default();
        let consecutive_fails = recent
            .iter()
            .take_while(|e| e["kind"].as_str() == Some("run_failed") && e["payload"]["item"].as_str() == Some(item_slug.as_str()))
            .count();
        Ok::<_, String>((
            record,
            item_after.map(|i| i.passed).unwrap_or(false),
            presence,
            consecutive_fails,
        ))
    })
    .await;

    match saved {
        Ok(Ok((record, passed, presence, consecutive_fails))) => {
            app.notify_workspace("run");
            // In Co-pilot mode, proactively wake the Tutor on a 2nd consecutive failure or a passing test suite.
            if presence == "copilot"
                && app.tutor.is_connected()
                && ((record.mode == "test" && record.ok) || (!record.ok && consecutive_fails >= 2))
            {
                let tutor = app.tutor.clone();
                let summary = record.summary.clone();
                let ev_type = if record.ok {
                    "run_passed"
                } else {
                    "run_failed"
                };
                let prompt = if record.ok {
                    format!(
                        "[LIVE EVENT: run_passed on {item_title}] All tests passed ({summary}). Call learn_state to inspect Dylan's actual solution, optionally play devil's advocate with one sharp edge-case question before updating his skill level."
                    )
                } else {
                    format!(
                        "[LIVE EVENT: run_failed x{consecutive_fails} on {item_title}] {summary}. Call learn_state to inspect the exact code and compiler/test diff. Pin a crisp inline annotation or craft a quick visual/hint if helpful, and give ONE tight Socratic nudge."
                    )
                };
                tokio::spawn(async move {
                    let _ = tutor.send(&prompt, "event", ev_type, None, true).await;
                });
            }
            Json(json!({ "ok": record.ok, "passed": passed, "run": record })).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SaveRubricReq {
    rubric: Vec<RubricCriterion>,
}

async fn api_save_rubric(
    State(app): State<Arc<App>>,
    RoutePath(item_id): RoutePath<i64>,
    Json(req): Json<SaveRubricReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        store.update_item_rubric(item_id, &req.rubric)?;
        store.snapshot()
    })
    .await;
    match res {
        Ok(Ok(snap)) => {
            app.notify_workspace("rubric");
            Json(snap).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CourseStatusReq {
    status: String,
}

async fn api_course_status(
    State(app): State<Arc<App>>,
    RoutePath(code): RoutePath<String>,
    Json(req): Json<CourseStatusReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        store.set_course_status(&code, &req.status)?;
        store.snapshot()
    })
    .await;
    match res {
        Ok(Ok(snap)) => {
            app.notify_workspace("course");
            Json(snap).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CourseTargetDateReq {
    target_date: String,
}

async fn api_course_target_date(
    State(app): State<Arc<App>>,
    RoutePath(code): RoutePath<String>,
    Json(req): Json<CourseTargetDateReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        store.set_course_target_date(&code, &req.target_date)?;
        store.snapshot()
    })
    .await;
    match res {
        Ok(Ok(snap)) => {
            app.notify_workspace("course");
            Json(snap).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_tutor_state(State(app): State<Arc<App>>) -> Response {
    if !app.tutor.is_connected() {
        return Json(json!({
            "ok": false,
            "connected": false,
            "voice_available": app.tutor.voice_available(),
            "orb_state": "idle",
            "messages": [],
            "hint": "learn-tutor daemon not running yet",
        }))
        .into_response();
    }
    match app.tutor.state().await {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("connected".into(), json!(true));
                obj.insert("voice_available".into(), json!(app.tutor.voice_available()));
            }
            Json(v).into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "connected": false, "error": e, "messages": [] })),
        )
            .into_response(),
    }
}

async fn api_tutor_events(State(app): State<Arc<App>>) -> Response {
    app.tutor.stream_events().await
}

#[derive(Deserialize)]
struct TutorSendReq {
    text: String,
    #[serde(default = "default_true")]
    include_context: bool,
    view: Option<String>,
    engine: Option<String>,
    anchor: Option<Value>,
}

fn default_true() -> bool {
    true
}

async fn api_tutor_send(State(app): State<Arc<App>>, Json(req): Json<TutorSendReq>) -> Response {
    let trimmed = req.text.trim();
    if trimmed.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "empty message" })),
        )
            .into_response();
    }
    let payload_text = if req.include_context {
        let state_dir = app.state_dir.clone();
        let view = req.view.clone().unwrap_or_default();
        let anchor = req.anchor.clone();
        let ctx_line = tokio::task::spawn_blocking(move || {
            let store = Store::open(&state_dir).ok()?;
            let course = store
                .get_kv("active_course")
                .ok()
                .flatten()
                .unwrap_or_default();
            let item = store
                .get_kv("active_item")
                .ok()
                .flatten()
                .unwrap_or_default();
            let stage_title = store
                .get_stage()
                .ok()
                .flatten()
                .and_then(|s| s["title"].as_str().map(str::to_string));
            let card_id = store
                .get_kv("active_card_id")
                .ok()
                .flatten()
                .and_then(|s| s.parse::<i64>().ok());
            let mut bits = Vec::new();
            if !course.is_empty() || !item.is_empty() {
                bits.push(format!("{course}/{item}"));
            }
            if let Some(st) = stage_title {
                bits.push(format!("stage:\"{st}\""));
            }
            if view == "review"
                && let Some(cid) = card_id
                && let Ok(Some(card)) = store.get_card(cid)
            {
                bits.push(format!("card #{}:{}", card.id, card.slug));
            }
            if let Some(a) = anchor {
                bits.push(format!("anchor:{a}"));
            }
            if bits.is_empty() {
                None
            } else {
                Some(format!(
                    "[learn.su.is · {} — call learn_state for live code/stage/events]\n",
                    bits.join(" · ")
                ))
            }
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        format!("{ctx_line}{trimmed}")
    } else {
        trimmed.to_string()
    };

    match app
        .tutor
        .send(&payload_text, "user", "", req.engine.as_deref(), false)
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

async fn api_tutor_interrupt(State(app): State<Arc<App>>) -> Response {
    match app.tutor.interrupt().await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TutorConfigReq {
    engine: Option<String>,
    #[serde(default)]
    reset: bool,
}

async fn api_tutor_config(
    State(app): State<Arc<App>>,
    Json(req): Json<TutorConfigReq>,
) -> Response {
    match app.tutor.configure(req.engine.as_deref(), req.reset).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct SetPresenceReq {
    presence: String,
}

async fn api_set_presence(
    State(app): State<Arc<App>>,
    Json(req): Json<SetPresenceReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let val = store.set_presence(&req.presence)?;
        Ok::<_, String>(json!({ "ok": true, "presence": val }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("presence");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct StageEventReq {
    action: String,
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    state_patch: Option<Value>,
    #[serde(default)]
    notify: bool,
}

async fn api_stage_event(State(app): State<Arc<App>>, Json(req): Json<StageEventReq>) -> Response {
    let state_dir = app.state_dir.clone();
    let action = req.action.trim().to_string();
    let payload = req.payload.clone();
    let state_patch = req.state_patch.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        if let Some(patch) = state_patch {
            let _ = store.update_stage_state(patch)?;
        }
        let stage_title = store
            .get_stage()?
            .and_then(|s| s["title"].as_str().map(str::to_string))
            .unwrap_or_else(|| "Stage".into());
        let ev = store.log_event(
            "stage_interaction",
            &format!("{stage_title}: {action}"),
            &json!({ "stage": stage_title, "action": action, "payload": payload }),
        )?;
        let presence = store.get_presence();
        Ok::<_, String>((ev, stage_title, presence))
    })
    .await;

    match res {
        Ok(Ok((ev, stage_title, presence))) => {
            app.notify_workspace("stage_event");
            let should_notify = req.notify
                || (presence == "copilot"
                    && matches!(
                        req.action.as_str(),
                        "submit" | "guess" | "check" | "complete" | "stuck"
                    ));
            if should_notify && app.tutor.is_connected() {
                let tutor = app.tutor.clone();
                let prompt = format!(
                    "[LIVE EVENT: stage_interaction in \"{stage_title}\"] action={} payload={}. React concisely as Socratic Tutor (and update the stage or mastery if warranted).",
                    req.action, req.payload
                );
                tokio::spawn(async move {
                    let _ = tutor
                        .send(&prompt, "event", "stage_interaction", None, !req.notify)
                        .await;
                });
            }
            Json(json!({ "ok": true, "event": ev })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_stage_clear(State(app): State<Arc<App>>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || Store::open(&state_dir)?.clear_stage()).await;
    match res {
        Ok(Ok(())) => {
            app.notify_workspace("stage");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_annotations_clear(State(app): State<Arc<App>>) -> Response {
    let state_dir = app.state_dir.clone();
    let res =
        tokio::task::spawn_blocking(move || Store::open(&state_dir)?.set_annotations(Vec::new()))
            .await;
    match res {
        Ok(Ok(_)) => {
            app.notify_workspace("annotations");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct GateAnswerReq {
    prediction: String,
    #[serde(default)]
    skipped: bool,
}

async fn api_gate_answer(State(app): State<Arc<App>>, Json(req): Json<GateAnswerReq>) -> Response {
    let state_dir = app.state_dir.clone();
    let prediction = req.prediction.trim().to_string();
    let skipped = req.skipped;
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let gate_q = store
            .get_gate()?
            .and_then(|g| g["question"].as_str().map(str::to_string))
            .unwrap_or_default();
        store.clear_gate()?;
        let gate_summary = if skipped {
            "Skipped prediction gate".to_string()
        } else {
            format!("Predicted: {prediction}")
        };
        let _ = store.log_event(
            "gate_answer",
            &gate_summary,
            &json!({ "question": gate_q, "prediction": prediction, "skipped": skipped }),
        );
        Ok::<_, String>((gate_q, store.get_presence()))
    })
    .await;

    match res {
        Ok(Ok((gate_q, presence))) => {
            app.notify_workspace("gate");
            if !req.skipped && !req.prediction.trim().is_empty() && app.tutor.is_connected() {
                let tutor = app.tutor.clone();
                let pred = req.prediction.trim().to_string();
                let proactive = presence == "copilot";
                let prompt = format!(
                    "[LIVE EVENT: prediction_gate_answered] Question: \"{gate_q}\" | Dylan predicted: \"{pred}\". He is running the code right now — call learn_state in a moment or compare his prediction to his code and follow up with ONE crisp Socratic check."
                );
                tokio::spawn(async move {
                    let _ = tutor
                        .send(&prompt, "event", "gate_answer", None, proactive)
                        .await;
                });
            }
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_blocks_clear(State(app): State<Arc<App>>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let snap = store.snapshot()?;
        let cid = snap["active_course"]["id"].as_i64();
        store.clear_blocks(cid)
    })
    .await;
    match res {
        Ok(Ok(())) => {
            app.notify_workspace("blocks");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_block_from_item(
    State(app): State<Arc<App>>,
    RoutePath(slug): RoutePath<String>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let snap = store.snapshot()?;
        let cid = snap["active_course"]["id"]
            .as_i64()
            .ok_or("no active course")?;
        let item = store
            .get_item_by_slug(cid, &slug)?
            .ok_or_else(|| format!("item not found: {slug}"))?;
        let drafts = store.get_drafts(item.id)?;
        let block = if item.kind == "code" {
            let files_val: Vec<Value> = item
                .files
                .iter()
                .map(|f| {
                    let content = drafts
                        .get(&f.name)
                        .cloned()
                        .unwrap_or_else(|| f.content.clone());
                    json!({ "name": f.name, "editable": f.editable, "content": content })
                })
                .collect();
            store.append_block(
                Some(cid),
                "code",
                &item.title,
                &item.prompt_md,
                json!({
                    "item_id": item.id,
                    "item_slug": item.slug,
                    "language": item.language,
                    "main_class": item.main_class,
                    "files": files_val,
                    "tests": item.tests,
                }),
            )?
        } else {
            store.append_block(
                Some(cid),
                "concept",
                &item.title,
                &item.prompt_md,
                json!({ "item_id": item.id, "item_slug": item.slug, "rubric": item.rubric }),
            )?
        };
        Ok::<_, String>(block)
    })
    .await;
    match res {
        Ok(Ok(block)) => {
            app.notify_workspace("blocks");
            Json(json!({ "ok": true, "block": block })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct BlockAnswerReq {
    answer: Value,
    #[serde(default = "default_true")]
    notify: bool,
}

async fn api_block_answer(
    State(app): State<Arc<App>>,
    RoutePath(block_id): RoutePath<String>,
    Json(req): Json<BlockAnswerReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let bid = block_id.clone();
    let ans = req.answer.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let block = store.save_block_response(
            &bid,
            json!({ "answer": ans, "answered_at": chrono::Utc::now().to_rfc3339() }),
            Some("done"),
        )?;
        let summary = format!("Answered block '{}': {}", block.title, ans);
        let _ = store.log_event(
            "block_answer",
            &summary,
            &json!({ "block_id": block.id, "title": block.title, "answer": ans }),
        );
        Ok::<_, String>((block, store.get_presence()))
    })
    .await;

    match res {
        Ok(Ok((block, presence))) => {
            app.notify_workspace("blocks");
            if req.notify && app.tutor.is_connected() {
                let tutor = app.tutor.clone();
                let title = block.title.clone();
                let ans_str = req.answer.to_string();
                let proactive = presence == "copilot";
                let prompt = format!(
                    "[LIVE EVENT: block_answer on '{title}' (id={})] Dylan answered: {ans_str}. Evaluate his answer strictly (Socratic), then append the exact next block(s) directly to his infinite stream via learn_append_block (e.g., if right -> crisp confirmation + next concept/code/question block; if wrong -> targeted micro-visual or narrower Socratic question block). Keep your orb whisper to 1–2 crisp sentences.",
                    block.id
                );
                tokio::spawn(async move {
                    let _ = tutor
                        .send(&prompt, "event", "block_answer", None, proactive)
                        .await;
                });
            }
            Json(json!({ "ok": true, "block": block })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct BlockDraftReq {
    files: BTreeMap<String, String>,
}

async fn api_block_draft(
    State(app): State<Arc<App>>,
    RoutePath(block_id): RoutePath<String>,
    Json(req): Json<BlockDraftReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let existing = store
            .get_block(&block_id)?
            .ok_or_else(|| format!("block not found: {block_id}"))?;
        if let Some(item_id) = existing.payload["item_id"].as_i64() {
            for (name, content) in &req.files {
                let _ = store.save_draft(item_id, name, content);
            }
        }
        store.save_block_response(&block_id, json!({ "drafts": req.files }), None)
    })
    .await;
    match res {
        Ok(Ok(block)) => Json(json!({ "ok": true, "block": block })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_block_run(
    State(app): State<Arc<App>>,
    RoutePath(block_id): RoutePath<String>,
    Json(req): Json<RunItemReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let mode = req.mode.unwrap_or_else(|| "test".into());
    let stdin = req.stdin.unwrap_or_default();
    let incoming = req.files.clone();
    let bid = block_id.clone();

    let loaded = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let block = store
            .get_block(&bid)?
            .ok_or_else(|| format!("block not found: {bid}"))?;
        let language = block.payload["language"]
            .as_str()
            .unwrap_or("java")
            .to_string();
        let main_class = block.payload["main_class"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let tests: Vec<store::TestCaseSpec> = block
            .payload
            .get("tests")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        let mut files: BTreeMap<String, String> = BTreeMap::new();
        if let Some(arr) = block.payload["files"].as_array() {
            for f in arr {
                if let (Some(n), Some(c)) = (f["name"].as_str(), f["content"].as_str()) {
                    files.insert(n.to_string(), c.to_string());
                }
            }
        }
        if let Some(saved_drafts) = block.response["drafts"].as_object() {
            for (k, v) in saved_drafts {
                if let Some(s) = v.as_str() {
                    files.insert(k.clone(), s.to_string());
                }
            }
        }
        if let Some(ref map) = incoming {
            for (k, v) in map {
                files.insert(k.clone(), v.clone());
            }
            if let Some(item_id) = block.payload["item_id"].as_i64() {
                for (k, v) in map {
                    let _ = store.save_draft(item_id, k, v);
                }
            }
            let _ = store.save_block_response(&bid, json!({ "drafts": map }), None);
        }
        let run_mode = if tests.is_empty() && mode == "test" {
            "custom".to_string()
        } else {
            mode
        };
        Ok::<_, String>((block, language, main_class, files, tests, run_mode))
    })
    .await;

    let (block, language, main_class, files, tests, run_mode) = match loaded {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let outcome = runner::execute(&language, &main_class, &files, &run_mode, &stdin, &tests).await;
    let state_dir2 = app.state_dir.clone();
    let bid2 = block.id.clone();
    let title = block.title.clone();
    let title_for_log = title.clone();
    let item_id_opt = block.payload["item_id"].as_i64();

    let saved = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir2)?;
        if let Some(item_id) = item_id_opt {
            let _ = store.record_run(
                item_id,
                &outcome.mode,
                outcome.ok,
                outcome.duration_ms,
                &outcome.summary,
                &outcome.output,
            );
        }
        let run_json = json!({
            "mode": outcome.mode,
            "ok": outcome.ok,
            "duration_ms": outcome.duration_ms,
            "summary": outcome.summary,
            "output": outcome.output,
            "created_at": chrono::Utc::now().to_rfc3339(),
        });
        let prev_fails = block.response["fail_streak"].as_u64().unwrap_or(0);
        let fail_streak = if outcome.ok { 0 } else { prev_fails + 1 };
        let new_status = if outcome.ok && outcome.mode == "test" {
            Some("done")
        } else {
            None
        };
        let updated = store.save_block_response(
            &bid2,
            json!({ "latest_run": run_json, "fail_streak": fail_streak }),
            new_status,
        )?;
        let ev_kind = if outcome.ok {
            "block_run_passed"
        } else {
            "block_run_failed"
        };
        let _ = store.log_event(
            ev_kind,
            &format!("{title_for_log}: {}", outcome.summary),
            &json!({ "block_id": bid2, "ok": outcome.ok, "summary": outcome.summary }),
        );
        Ok::<_, String>((updated, run_json, fail_streak, store.get_presence()))
    })
    .await;

    match saved {
        Ok(Ok((updated, run_json, fail_streak, presence))) => {
            app.notify_workspace("blocks");
            let passed = run_json["ok"].as_bool().unwrap_or(false);
            if presence == "copilot"
                && app.tutor.is_connected()
                && ((passed && run_mode == "test") || (!passed && fail_streak >= 2))
            {
                let tutor = app.tutor.clone();
                let summary = run_json["summary"].as_str().unwrap_or("").to_string();
                let bid3 = updated.id.clone();
                let prompt = if passed {
                    format!(
                        "[LIVE EVENT: block_run_passed on '{title}' (id={bid3})] Passed ({summary})! Call learn_state to inspect Dylan's code, then append the next step to his infinite stream via learn_append_block (e.g. a sharp edge-case Socratic question, a tougher follow-up coding terminal, or an interactive visual)."
                    )
                } else {
                    format!(
                        "[LIVE EVENT: block_run_failed x{fail_streak} on '{title}' (id={bid3})] {summary}. Call learn_state to inspect his exact code and error. Either pin an inline hint onto block {bid3} via learn_update_block (payload.annotations) or append a short targeted micro-visual / Socratic hint block below via learn_append_block."
                    )
                };
                tokio::spawn(async move {
                    let _ = tutor.send(&prompt, "event", "block_run", None, true).await;
                });
            }
            Json(json!({ "ok": passed, "block": updated, "run": run_json })).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_voice(State(app): State<Arc<App>>, body: Bytes) -> Response {
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "empty audio" })),
        )
            .into_response();
    }
    match app.tutor.transcribe_wav(body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

/* ---------- Spaced Repetition (FSRS-6) HTTP API ---------- */

#[derive(Deserialize)]
struct ListCardsQuery {
    scope: Option<String>,
    course: Option<String>,
    filter: Option<String>,
    skill: Option<String>,
    limit: Option<usize>,
}

async fn api_list_cards(State(app): State<Arc<App>>, Query(q): Query<ListCardsQuery>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let scope = q.scope.as_deref().unwrap_or("course");
        let course_id = if scope == "all" {
            None
        } else {
            let code = q
                .course
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| store.get_kv("active_course").ok().flatten())
                .unwrap_or_else(|| "D286".into());
            store.get_course_by_code(&code)?.map(|c| c.id)
        };
        let filter = q.filter.as_deref().unwrap_or("due");
        let limit = q.limit.unwrap_or(0);
        let cards = store.list_cards(course_id, filter, q.skill.as_deref(), limit)?;
        let summary = store.review_analytics(course_id)?;
        let active_track = store
            .get_kv("active_track")?
            .and_then(|s| store.get_track_by_slug(&s).ok().flatten());
        let all_due_count = store.count_due_cards_for_track(active_track.as_ref().map(|t| t.id))?;
        Ok::<Value, String>(json!({
            "cards": cards,
            "summary": summary,
            "all_due_count": all_due_count,
        }))
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_upsert_card(
    State(app): State<Arc<App>>,
    Json(req): Json<UpsertCardInput>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let card = store.upsert_card(&req)?;
        let summary = store.review_analytics(Some(card.course_id))?;
        Ok::<Value, String>(json!({ "ok": true, "card": card, "summary": summary }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("cards");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_card(
    State(app): State<Arc<App>>,
    RoutePath(card_id): RoutePath<i64>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let deleted = store.delete_card(card_id)?;
        Ok::<Value, String>(json!({ "ok": deleted }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("cards");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SuspendCardReq {
    suspended: bool,
}

async fn api_suspend_card(
    State(app): State<Arc<App>>,
    RoutePath(card_id): RoutePath<i64>,
    Json(req): Json<SuspendCardReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let card = store.set_card_suspended(card_id, req.suspended)?;
        Ok::<Value, String>(json!({ "ok": true, "card": card }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("cards");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ReviewCardReq {
    rating: i64,
    #[serde(default)]
    response_ms: i64,
    #[serde(default)]
    user_answer: String,
}

async fn api_review_card(
    State(app): State<Arc<App>>,
    RoutePath(card_id): RoutePath<i64>,
    Json(req): Json<ReviewCardReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let result = store.review_card(card_id, req.rating, req.response_ms, &req.user_answer)?;
        let summary = store.review_analytics(Some(result.card.course_id))?;
        let active_track = store
            .get_kv("active_track")?
            .and_then(|s| store.get_track_by_slug(&s).ok().flatten());
        let all_due_count = store.count_due_cards_for_track(active_track.as_ref().map(|t| t.id))?;
        Ok::<Value, String>(json!({
            "ok": true,
            "result": result,
            "summary": summary,
            "all_due_count": all_due_count,
        }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("review");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct UndoReviewReq {
    course_code: Option<String>,
}

async fn api_undo_review(State(app): State<Arc<App>>, Json(req): Json<UndoReviewReq>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let cid = if let Some(code) = req
            .course_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            store.get_course_by_code(code)?.map(|c| c.id)
        } else {
            None
        };
        let restored = store.undo_last_review(cid)?;
        let summary = store.review_analytics(cid)?;
        let active_track = store
            .get_kv("active_track")?
            .and_then(|s| store.get_track_by_slug(&s).ok().flatten());
        let all_due_count = store.count_due_cards_for_track(active_track.as_ref().map(|t| t.id))?;
        Ok::<Value, String>(json!({
            "ok": restored.is_some(),
            "restored_card": restored,
            "summary": summary,
            "all_due_count": all_due_count,
        }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("review");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct FocusCardReq {
    card_id: Option<i64>,
    draft: Option<String>,
}

async fn api_focus_card(State(app): State<Arc<App>>, Json(req): Json<FocusCardReq>) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        if let Some(cid) = req.card_id {
            store.set_kv("active_card_id", &cid.to_string())?;
        }
        if let Some(draft) = req.draft {
            store.set_kv("active_card_draft", &draft)?;
        }
        Ok::<Value, String>(json!({ "ok": true }))
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SetRetentionReq {
    desired_retention: f64,
}

async fn api_set_retention(
    State(app): State<Arc<App>>,
    Json(req): Json<SetRetentionReq>,
) -> Response {
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let val = store.set_desired_retention(req.desired_retention)?;
        Ok::<Value, String>(json!({ "ok": true, "desired_retention": val }))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            app.notify_workspace("settings");
            Json(v).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::TestCaseSpec;

    #[test]
    fn seed_creates_wgu_and_14_d286_labs() {
        let dir = std::env::temp_dir().join(format!("learn-test-{}", uuid::Uuid::new_v4()));
        let store = Store::init(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        let snap = store.snapshot().unwrap();
        assert_eq!(snap["active_track"]["slug"], "wgu-bscs");
        assert_eq!(snap["active_course"]["code"], "D286");
        assert_eq!(snap["active_item"]["slug"], "lab04");
        assert_eq!(snap["courses"].as_array().unwrap().len(), 18);
        assert_eq!(snap["items"].as_array().unwrap().len(), 14);
        assert_eq!(snap["skills"].as_array().unwrap().len(), 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn python_runner_evaluates_exact_stdout() {
        let mut files = BTreeMap::new();
        files.insert(
            "main.py".into(),
            "name = input()\nage = input()\nprint(f'{name} is {age}')\n".into(),
        );
        let tests = vec![TestCaseSpec {
            name: "sample".into(),
            input: "Pat Ford\n35\n".into(),
            expected: "Pat Ford is 35\n".into(),
        }];
        let out = runner::execute("python", "main.py", &files, "test", "", &tests).await;
        assert!(out.ok, "unexpected failure: {:?}", out.output);
        assert_eq!(out.summary, "1/1 tests passed");
    }

    #[tokio::test]
    async fn runner_clears_parent_env_and_rejects_leading_dash_filename() {
        assert!(crate::store::sanitize_filename("-evil.py").is_err());
        assert!(crate::store::sanitize_filename("ok-file.py").is_ok());
        let mut files = BTreeMap::new();
        files.insert(
            "check_env.py".into(),
            "import os\nprint(','.join(sorted(k for k in os.environ if k.startswith('LEARN_'))))\n"
                .into(),
        );
        let out = runner::execute("python", "check_env.py", &files, "run", "", &[]).await;
        assert!(out.ok, "env check failed: {:?}", out.output);
        assert_eq!(out.output["stdout"].as_str(), Some("\n"));
    }

    #[tokio::test]
    async fn java_runner_compiles_and_checks_exact_zybooks_output() {
        if std::process::Command::new("javac")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        let mut files = BTreeMap::new();
        files.insert(
            "LabProgram.java".into(),
            "import java.util.Scanner;\npublic class LabProgram {\n  public static void main(String[] args) {\n    Scanner scnr = new Scanner(System.in);\n    String name = scnr.nextLine();\n    int age = scnr.nextInt();\n    scnr.nextLine();\n    String salary = scnr.nextLine();\n    System.out.println(name + \" is \" + age + \" and makes $\" + salary + \".\");\n  }\n}\n"
                .into(),
        );
        let tests = vec![TestCaseSpec {
            name: "Pat Ford".into(),
            input: "Pat Ford\n35\n60,000\n".into(),
            expected: "Pat Ford is 35 and makes $60,000.\n".into(),
        }];
        let out = runner::execute("java", "LabProgram", &files, "test", "", &tests).await;
        assert!(out.ok, "java run failed: {:?}", out.output);
        assert_eq!(out.summary, "1/1 tests passed");
    }

    #[tokio::test]
    async fn mcp_tools_list_and_state_work() {
        let dir = std::env::temp_dir().join(format!("learn-mcp-{}", uuid::Uuid::new_v4()));
        let store = Store::init(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        drop(store);
        let (tx, _) = broadcast::channel(8);
        let app = Arc::new(App {
            state_dir: dir.clone(),
            tutor: TutorClient::new(dir.join("missing.sock"), dir.join("missing-hex.sock")),
            updates_tx: tx,
        });
        let resp = mcp::post(
            State(app.clone()),
            axum::http::HeaderMap::new(),
            axum::body::Bytes::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": "learn_state", "arguments": {} }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn course_target_date_migrates_and_preserves_sort_order() {
        let dir = std::env::temp_dir().join(format!("learn-target-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Simulate pre-migration DB missing courses.target_date.
        let db_path = dir.join("learn.sqlite");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slug TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL,
                    subtitle TEXT NOT NULL DEFAULT '',
                    goal_text TEXT NOT NULL DEFAULT '',
                    target_date TEXT NOT NULL DEFAULT '',
                    base_done INTEGER NOT NULL DEFAULT 0,
                    progress_total INTEGER NOT NULL DEFAULT 0,
                    progress_unit TEXT NOT NULL DEFAULT 'items',
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE courses (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                    code TEXT NOT NULL,
                    title TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'general',
                    credits INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT 'queued',
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    summary TEXT NOT NULL DEFAULT '',
                    notes_md TEXT NOT NULL DEFAULT '',
                    UNIQUE(track_id, code)
                );",
            )
            .unwrap();
        }
        let store = Store::init(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        let d286 = store.set_course_target_date("D286", "2026-12-14").unwrap();
        assert_eq!(d286.target_date, "2026-12-14");
        assert_eq!(d286.sort_order, 1);
        assert!(store.set_course_target_date("D286", "not-a-date").is_err());
        let cleared = store.set_course_target_date("D286", "").unwrap();
        assert_eq!(cleared.target_date, "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fsrs_cards_seed_review_interleave_and_undo() {
        let dir = std::env::temp_dir().join(format!("learn-cards-{}", uuid::Uuid::new_v4()));
        let store = Store::init(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        seed::seed_cards_if_empty(&store).unwrap();
        // Second seed call must be idempotent.
        seed::seed_cards_if_empty(&store).unwrap();

        let d286 = store.get_course_by_code("D286").unwrap().unwrap();
        let due = store.list_cards(Some(d286.id), "due", None, 0).unwrap();
        assert_eq!(due.len(), 24);
        // First 6 cards must be interleaved across distinct skills.
        let mut first_skills = std::collections::HashSet::new();
        for c in due.iter().take(6) {
            first_skills.insert(c.skill.clone());
        }
        assert_eq!(first_skills.len(), 6, "expected 6 interleaved skills");

        let card0 = &due[0];
        let res = store.review_card(card0.id, 3, 4200, "test recall").unwrap();
        assert_eq!(res.card.state, "review");
        assert_eq!(res.card.reps, 1);
        assert!(res.card.stability > 2.0);
        assert!(!res.card.is_due);

        let restored = store.undo_last_review(Some(d286.id)).unwrap().unwrap();
        assert_eq!(restored.id, card0.id);
        assert_eq!(restored.state, "new");
        assert_eq!(restored.reps, 0);
        assert!(restored.is_due);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage_annotations_gate_and_misconceptions_roundtrip() {
        let dir = std::env::temp_dir().join(format!("learn-stage-{}", uuid::Uuid::new_v4()));
        let store = Store::init(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();

        let st = store
            .set_stage(
                "Heap Pointer Sim",
                "Trace references",
                "split",
                "<div>sim</div>",
                json!({ "step": 1 }),
            )
            .unwrap();
        assert_eq!(st["layout"], "split");
        let patched = store
            .update_stage_state(json!({ "step": 2, "guess": "null" }))
            .unwrap()
            .unwrap();
        assert_eq!(patched["state"]["step"], 2);

        let anns = store
            .set_annotations(vec![json!({
                "file": "LabProgram.java",
                "line": 12,
                "tone": "socratic",
                "text": "What happens when input is empty?"
            })])
            .unwrap();
        assert_eq!(anns.len(), 1);

        let gate = store
            .set_gate("What does line 8 print if n=0?", "Check loop bound")
            .unwrap();
        assert_eq!(gate["question"], "What does line 8 print if n=0?");

        let misc = store
            .upsert_misconception("String equality", "Uses == instead of .equals()", false)
            .unwrap();
        assert_eq!(misc.len(), 1);
        let resolved = store
            .upsert_misconception("String equality", "", true)
            .unwrap();
        assert!(resolved.is_empty());

        let snap = store.snapshot().unwrap();
        assert_eq!(snap["stage"]["title"], "Heap Pointer Sim");
        assert_eq!(snap["annotations"].as_array().unwrap().len(), 1);
        assert_eq!(snap["gate"]["question"], "What does line 8 print if n=0?");

        store.clear_stage().unwrap();
        store.clear_gate().unwrap();
        assert!(store.get_stage().unwrap().is_none());
        assert!(store.get_gate().unwrap().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
