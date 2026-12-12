//! Personal distraction-free learning platform (`https://learn.su.is`):
//! structured tracks/courses/items, instant sandboxed local code compilation
//! and zyBooks-style test diffs, live Libri Tutor session sync, and a loopback
//! MCP door for Tutor workspace agency.

mod libri;
mod mcp;
mod runner;
mod seed;
mod store;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Path as RoutePath, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post, put};
use futures_util::stream::Stream;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::libri::LibriBridge;
use crate::store::{RubricCriterion, Store, UpsertItemInput};

const UI_HTML: &str = include_str!("ui.html");

pub struct App {
    pub state_dir: PathBuf,
    pub libri: LibriBridge,
    pub updates_tx: broadcast::Sender<String>,
}

impl App {
    pub fn notify_workspace(&self, reason: &str) {
        let _ = self.updates_tx.send(reason.to_string());
    }
}

#[tokio::main]
async fn main() {
    let listen = env::var("LEARN_LISTEN").unwrap_or_else(|_| "127.0.0.1:8994".into());
    let mcp_listen = env::var("LEARN_MCP_LISTEN").unwrap_or_else(|_| "127.0.0.1:8995".into());
    let state_dir =
        PathBuf::from(env::var("LEARN_STATE").unwrap_or_else(|_| "/var/lib/learn".into()));
    let libri_socket = PathBuf::from(
        env::var("LEARN_LIBRI_SOCKET").unwrap_or_else(|_| "/run/libri-core/client.sock".into()),
    );
    let libri_token = PathBuf::from(
        env::var("LEARN_LIBRI_TOKEN_FILE")
            .unwrap_or_else(|_| state_dir.join("libri.token").to_string_lossy().into_owned()),
    );

    {
        let store = Store::open(&state_dir).expect("open learn sqlite");
        seed::seed_if_empty(&store).expect("seed learn curriculum");
    }

    let (updates_tx, _) = broadcast::channel(64);
    let app = Arc::new(App {
        state_dir,
        libri: LibriBridge::new(libri_socket, libri_token),
        updates_tx,
    });

    let web_router = Router::new()
        .route("/", get(serve_ui))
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
        .route("/api/courses/{code}/target-date", put(api_course_target_date))
        .route("/api/tutor/sessions", get(api_tutor_sessions))
        .route("/api/tutor/history", get(api_tutor_history))
        .route("/api/tutor/events", get(api_tutor_events))
        .route("/api/tutor/send", post(api_tutor_send))
        .route("/api/tutor/interrupt", post(api_tutor_interrupt))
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

async fn serve_ui() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn health(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "libri_connected": app.libri.is_configured(),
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
            match rx.recv().await {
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
        Ok::<_, String>((record, item_after.map(|i| i.passed).unwrap_or(false)))
    })
    .await;

    match saved {
        Ok(Ok((record, passed))) => {
            app.notify_workspace("run");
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

async fn api_tutor_sessions(State(app): State<Arc<App>>) -> Response {
    if !app.libri.is_configured() {
        return Json(json!({
            "connected": false,
            "sessions": [],
            "selected": null,
            "hint": format!("Waiting for Libri credential at {}", app.libri.token_path().display()),
        }))
        .into_response();
    }
    let saved_id = {
        let state_dir = app.state_dir.clone();
        tokio::task::spawn_blocking(move || {
            Store::open(&state_dir)
                .ok()
                .and_then(|s| s.get_kv("tutor_session_id").ok().flatten())
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default()
    };
    match app.libri.list_sessions().await {
        Ok(sessions) => {
            let selected = sessions
                .iter()
                .find(|s| !saved_id.is_empty() && s.id == saved_id)
                .or_else(|| sessions.iter().find(|s| s.is_tutor))
                .or_else(|| sessions.first())
                .map(|s| s.id.clone());
            Json(json!({
                "connected": true,
                "sessions": sessions,
                "selected": selected,
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "connected": false, "error": e, "sessions": [] })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct TutorQuery {
    session: String,
    since: Option<String>,
}

async fn api_tutor_history(State(app): State<Arc<App>>, Query(q): Query<TutorQuery>) -> Response {
    match app.libri.history(&q.session).await {
        Ok(data) => Json(data).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

async fn api_tutor_events(
    State(app): State<Arc<App>>,
    headers: axum::http::HeaderMap,
    Query(q): Query<TutorQuery>,
) -> Response {
    let last_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    app.libri
        .stream_events(&q.session, last_id.or(q.since.as_deref()))
        .await
}

#[derive(Deserialize)]
struct TutorSendReq {
    session: String,
    text: String,
    #[serde(default = "default_true")]
    include_context: bool,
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
        let ctx_line = tokio::task::spawn_blocking(move || {
            let store = Store::open(&state_dir).ok()?;
            let course = store.get_kv("active_course").ok().flatten().unwrap_or_default();
            let item = store.get_kv("active_item").ok().flatten().unwrap_or_default();
            if course.is_empty() && item.is_empty() {
                None
            } else {
                Some(format!(
                    "[learn.su.is · {course}/{item} — call learn_state to read live code & test results]\n"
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

    match app.libri.send_input(&req.session, &payload_text).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TutorInterruptReq {
    session: String,
}

async fn api_tutor_interrupt(
    State(app): State<Arc<App>>,
    Json(req): Json<TutorInterruptReq>,
) -> Response {
    match app.libri.interrupt(&req.session).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::TestCaseSpec;

    #[test]
    fn seed_creates_wgu_and_14_d286_labs() {
        let dir = std::env::temp_dir().join(format!("learn-test-{}", uuid::Uuid::new_v4()));
        let store = Store::open(&dir).unwrap();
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
        let store = Store::open(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        drop(store);
        let (tx, _) = broadcast::channel(8);
        let app = Arc::new(App {
            state_dir: dir.clone(),
            libri: LibriBridge::new(dir.join("missing.sock"), dir.join("missing.token")),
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
        let store = Store::open(&dir).unwrap();
        seed::seed_if_empty(&store).unwrap();
        let d286 = store.set_course_target_date("D286", "2026-12-14").unwrap();
        assert_eq!(d286.target_date, "2026-12-14");
        assert_eq!(d286.sort_order, 1);
        assert!(store.set_course_target_date("D286", "not-a-date").is_err());
        let cleared = store.set_course_target_date("D286", "").unwrap();
        assert_eq!(cleared.target_date, "");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
