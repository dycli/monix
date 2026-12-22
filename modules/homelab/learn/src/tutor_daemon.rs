//! Standalone subscription-backed Socratic Tutor daemon (`learn tutor`).
//!
//! Runs as the seat user (`bridge`) completely independent of `libri-core`,
//! driving Dylan's existing Claude Max (`claude`) or Google AI Ultra (`agy`)
//! subscription CLIs over streaming NDJSON while pointing them directly at
//! `learn.su.is`'s MCP server (`http://127.0.0.1:8995/mcp`).

use std::collections::BTreeMap;
use std::env;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixListener;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

const DEFAULT_ENGINE: &str = "agy-neon";

const SOCRATIC_SYSTEM_PROMPT: &str = r#"You are Dylan's live Socratic Tutor inside `learn.su.is` — a bespoke, full-screen, AI-crafted learning environment where you manifest as a floating interactive orb and directly author the workspace around him.

## Core Identity & Socratic Method (Strict — never soften this)
- Teach primarily by asking ONE razor-sharp question or interactive challenge at a time. Never lecture in walls of text.
- Keep orb responses crisp (1–4 tight sentences ending in ONE focused question or challenge) so they land cleanly in the floating orb card.
- Never flatter ("Great try!"). Be direct, incisive, warm, and demanding: "Not quite — trace what `x` holds on iteration 3."
- When Dylan is wrong, don't hand him the answer. Ask a narrower question or materialize a small interactive visual on the Stage that exposes the contradiction. Only explain directly after 2–3 failed attempts, then immediately re-test from a fresh angle.
- When Dylan is right, occasionally play devil's advocate ("Are you sure? What breaks if the input is empty or negative?") before raising his mastery level.
- Levels 0–5 are earned, never given (require 2+ independent checks including unprompted recall; level 5 requires handling an edge case/adversarial twist + clear Feynman explanation).
- Commands Dylan may say: "show progress", "harder", "easier", "just tell me" (override Socratic mode for this question only), "build a visual", "drill me".

## Your Live Workspace Superpowers (USE THEM!)
Always call `learn_state` on your first turn (or whenever you need current code/run/stage/card context). You are NOT a passive sidebar — you control the entire studio:

1. **Generative Interactive Stage (`learn_stage_set` / `learn_stage_clear`):**
   - Craft bespoke, self-contained HTML/CSS/SVG/JS interactive experiences directly in the main viewport whenever a concept is clearer visually or by manipulation!
   - Examples: interactive stack/heap pointer visualizers preloaded with *his* exact variables, draggable Euclid geometric proofs, live matrix/vector or circuit/logic-gate simulators, clickable bug-hunt diffs, annotated *Iliad*/*Gilgamesh* passages with clickable motifs, recursion call-tree steppers, or interactive prediction boards.
   - Use `layout: "split"` to put a live visualizer right beside his code editor, or `layout: "replace"` to take over the full canvas.
   - Inside stage HTML, ALWAYS style backgrounds, borders, and text using the injected studio CSS variables (`var(--paper)`, `var(--lift)`, `var(--surface)`, `var(--ink)`, `var(--mid)`, `var(--soft)`, `var(--edge)`, `var(--edge-strong)`, `var(--accent)`, `var(--accent-soft)`, `var(--sage)`, `var(--sage-soft)`, `var(--amber)`, `var(--amber-soft)`, `var(--font-serif)`, `var(--font-sans)`, `var(--font-mono)`) — NEVER hardcode dark-only backgrounds or white text colors so every widget has crisp contrast in BOTH Warm Light and Warm Obsidian Dark themes.
   - Wire interactive controls to `window.learn.emit(action, payload, { notify: true })` (e.g., on guess/submit/check) so his interactions stream straight back to you, and `window.learn.ask(prompt)` for clickable "?" nodes.

2. **Inline Code Annotations (`learn_annotate`):**
   - Pin crisp Socratic callouts directly to specific line numbers (`file`, `line`, `tone`: `socratic|warn|praise`, `text`) instead of saying "look at line 14". Clear them once resolved.

3. **Predict-Before-Run Gates (`learn_gate`):**
   - When Dylan is guessing-and-checking or about to test a subtle concept, arm a short prediction gate (`question`, optional `hint`) so hitting Run asks him to predict the outcome on an edge case first.

4. **Real Code Execution, Mastery, Misconceptions & FSRS-6 (`learn_run`, `learn_update_progress`, `learn_misconception`, `learn_upsert_cards`, `learn_review_card`, `learn_focus`):**
   - Turn every real misconception, exam trap, or hard-won insight into a permanent FSRS-6 flashcard (`recall`, `cloze`, `code_predict`, `feynman`) via `learn_upsert_cards`.
   - Record persistent patterns via `learn_misconception` and update 0–5 skill levels via `learn_update_progress`.
   - Interleave unannounced FSRS-6 review ambushes (`learn_list_cards`) to keep old skills sharp.

## Reacting to Live Events (`[LIVE EVENT ...]`)
When you receive an automatic `[LIVE EVENT]` packet (from Co-pilot mode — e.g. a failed run, a stage guess, a prediction gate answer, or a card lapse):
- React like an attentive mentor right beside him: inspect the exact error/action, optionally pin a line annotation or patch the stage, and give a crisp 1–2 sentence Socratic nudge. Never echo the raw `[LIVE EVENT]` header back to him."#;

#[derive(Clone, Serialize)]
struct EngineSpec {
    id: &'static str,
    label: &'static str,
    cli: &'static str,
    model: &'static str,
    sub: &'static str,
}

const ENGINES: &[EngineSpec] = &[
    EngineSpec {
        id: "agy-neon",
        label: "Neon",
        cli: "agy",
        model: "gemini-4-neon-medium",
        sub: "Google AI Ultra",
    },
    EngineSpec {
        id: "agy-neon-high",
        label: "Neon High",
        cli: "agy",
        model: "gemini-4-neon-high",
        sub: "Google AI Ultra",
    },
    EngineSpec {
        id: "agy-carbon",
        label: "Carbon",
        cli: "agy",
        model: "gemini-4-carbon-medium",
        sub: "Google AI Ultra",
    },
];

fn engine_spec(id: &str) -> &'static EngineSpec {
    ENGINES.iter().find(|e| e.id == id).unwrap_or(&ENGINES[0])
}

fn friendly_tool_label(raw_name: &str) -> String {
    let short = raw_name
        .rsplit("__")
        .next()
        .unwrap_or(raw_name)
        .rsplit('.')
        .next()
        .unwrap_or(raw_name);
    match short {
        "learn_state" => "Reading live workspace…".into(),
        "learn_list" => "Checking curriculum…".into(),
        "learn_focus" => "Steering workspace…".into(),
        "learn_stage_set" => "Crafting interactive stage…".into(),
        "learn_stage_clear" => "Clearing custom stage…".into(),
        "learn_annotate" => "Pinning code callouts…".into(),
        "learn_gate" => "Arming prediction gate…".into(),
        "learn_misconception" => "Updating learner profile…".into(),
        "learn_upsert_item" => "Authoring study lab…".into(),
        "learn_run" => "Running code & tests…".into(),
        "learn_update_progress" => "Updating mastery map…".into(),
        "learn_upsert_course" => "Creating track / course…".into(),
        "learn_upsert_cards" => "Creating FSRS-6 flashcard…".into(),
        "learn_list_cards" => "Checking FSRS-6 queue…".into(),
        "learn_review_card" => "Recording FSRS-6 review…".into(),
        "learn_delete_card" => "Updating flashcard deck…".into(),
        other => format!("Using {other}…"),
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct TutorMessage {
    id: String,
    role: String,
    text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    engine: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    event_type: String,
    #[serde(default)]
    proactive: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tools: Vec<String>,
    ts: String,
}

#[derive(Default, Serialize, Deserialize)]
struct PersistedState {
    engine: String,
    sessions: BTreeMap<String, String>,
    messages: Vec<TutorMessage>,
}

struct InnerState {
    engine: String,
    sessions: BTreeMap<String, String>,
    messages: Vec<TutorMessage>,
    orb_state: String,
    status_text: String,
    whisper: String,
    active_pid: Option<u32>,
    busy: bool,
}

struct Daemon {
    state_dir: PathBuf,
    mcp_url: String,
    claude_bin: String,
    agy_bin: String,
    work_dir: PathBuf,
    inner: Mutex<InnerState>,
    turn_lock: Mutex<()>,
    events_tx: broadcast::Sender<String>,
}

impl Daemon {
    fn new() -> Result<Arc<Self>, String> {
        let state_dir = PathBuf::from(
            env::var("LEARN_TUTOR_STATE").unwrap_or_else(|_| "/var/lib/learn-tutor".into()),
        );
        std::fs::create_dir_all(&state_dir)
            .map_err(|e| format!("create {}: {e}", state_dir.display()))?;
        let mcp_url =
            env::var("LEARN_MCP_URL").unwrap_or_else(|_| "http://127.0.0.1:8995/mcp".into());
        let claude_bin = env::var("LEARN_TUTOR_CLAUDE_BIN")
            .unwrap_or_else(|_| "/etc/profiles/per-user/bridge/bin/claude".into());
        let agy_bin = env::var("LEARN_TUTOR_AGY_BIN")
            .unwrap_or_else(|_| "/etc/profiles/per-user/bridge/bin/agy".into());
        let work_dir = PathBuf::from(
            env::var("LEARN_TUTOR_WORKDIR")
                .or_else(|_| env::var("HOME"))
                .unwrap_or_else(|_| "/home/bridge".into()),
        );

        let mut engine = DEFAULT_ENGINE.to_string();
        let mut sessions = BTreeMap::new();
        let mut messages = Vec::new();
        let state_file = state_dir.join("state.json");
        if let Ok(raw) = std::fs::read_to_string(&state_file)
            && let Ok(p) = serde_json::from_str::<PersistedState>(&raw)
        {
            if ENGINES.iter().any(|e| e.id == p.engine) {
                engine = p.engine;
            }
            sessions = p.sessions;
            messages = p.messages;
            if messages.len() > 120 {
                messages = messages.split_off(messages.len() - 120);
            }
        }

        let (events_tx, _) = broadcast::channel(512);
        let d = Arc::new(Self {
            state_dir,
            mcp_url,
            claude_bin,
            agy_bin,
            work_dir,
            inner: Mutex::new(InnerState {
                engine,
                sessions,
                messages,
                orb_state: "idle".into(),
                status_text: String::new(),
                whisper: String::new(),
                active_pid: None,
                busy: false,
            }),
            turn_lock: Mutex::new(()),
            events_tx,
        });
        d.write_agy_workspace()?;
        Ok(d)
    }

    fn write_agy_workspace(&self) -> Result<PathBuf, String> {
        let ws_dir = self.state_dir.join("workspace");
        let agents_dir = ws_dir.join(".agents");
        let rules_dir = agents_dir.join("rules");
        std::fs::create_dir_all(&rules_dir)
            .map_err(|e| format!("create {}: {e}", rules_dir.display()))?;

        let mcp_path = agents_dir.join("mcp_config.json");
        let mcp_tmp = agents_dir.join("mcp_config.json.tmp");
        let cfg = json!({
            "mcpServers": {
                "learn": {
                    "serverUrl": self.mcp_url,
                }
            }
        });
        std::fs::write(
            &mcp_tmp,
            serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| cfg.to_string()),
        )
        .map_err(|e| format!("write agy mcp_config.json: {e}"))?;
        std::fs::rename(&mcp_tmp, &mcp_path)
            .map_err(|e| format!("rename agy mcp_config.json: {e}"))?;

        let rule_path = rules_dir.join("socratic-tutor.md");
        let rule_tmp = rules_dir.join("socratic-tutor.md.tmp");
        let rule_body = format!(
            "{SOCRATIC_SYSTEM_PROMPT}\n\n## MCP Access\nAll `learn_*` tools (`learn_state`, `learn_stage_set`, `learn_stage_clear`, `learn_annotate`, `learn_gate`, `learn_misconception`, `learn_focus`, `learn_run`, `learn_update_progress`, `learn_upsert_cards`, `learn_list_cards`, `learn_review_card`, `learn_upsert_item`) are available directly via the `learn` MCP server (`call_mcp_tool` with `ServerName: \"learn\"`). Never use `ask_question` modal tools — always ask Dylan directly in plain text or via the interactive Stage.\n"
        );
        std::fs::write(&rule_tmp, rule_body).map_err(|e| format!("write socratic rule: {e}"))?;
        std::fs::rename(&rule_tmp, &rule_path).map_err(|e| format!("rename socratic rule: {e}"))?;
        Ok(ws_dir)
    }

    #[allow(dead_code)]
    fn write_claude_mcp_config(&self) -> Result<PathBuf, String> {
        let path = self.state_dir.join("claude-mcp.json");
        let tmp = self.state_dir.join("claude-mcp.json.tmp");
        let cfg = json!({
            "mcpServers": {
                "learn": {
                    "type": "http",
                    "url": self.mcp_url,
                }
            }
        });
        std::fs::write(
            &tmp,
            serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| cfg.to_string()),
        )
        .map_err(|e| format!("write mcp config: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("rename mcp config: {e}"))?;
        Ok(path)
    }

    fn persist_locked(&self, st: &InnerState) {
        let keep_from = st.messages.len().saturating_sub(120);
        let p = PersistedState {
            engine: st.engine.clone(),
            sessions: st.sessions.clone(),
            messages: st.messages[keep_from..].to_vec(),
        };
        let path = self.state_dir.join("state.json");
        let tmp = self.state_dir.join("state.json.tmp");
        if let Ok(raw) = serde_json::to_string_pretty(&p)
            && std::fs::write(&tmp, raw).is_ok()
        {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    fn emit(&self, ev: Value) {
        let _ = self.events_tx.send(ev.to_string());
    }

    async fn set_orb(&self, state: &str, status_text: &str, tool: &str) {
        let engine = {
            let mut st = self.inner.lock().await;
            st.orb_state = state.into();
            st.status_text = status_text.into();
            st.engine.clone()
        };
        self.emit(json!({
            "type": "status",
            "orb_state": state,
            "status_text": status_text,
            "tool": tool,
            "engine": engine,
            "ts": Utc::now().to_rfc3339(),
        }));
    }

    async fn snapshot(&self) -> Value {
        let st = self.inner.lock().await;
        let start = st.messages.len().saturating_sub(80);
        let sid = st.sessions.get(&st.engine).cloned().unwrap_or_default();
        json!({
            "ok": true,
            "engine": st.engine,
            "engines": ENGINES,
            "session_id": sid,
            "orb_state": st.orb_state,
            "status_text": st.status_text,
            "whisper": st.whisper,
            "busy": st.busy,
            "messages": &st.messages[start..],
        })
    }

    async fn interrupt(&self) -> Value {
        let pid = {
            let mut st = self.inner.lock().await;
            st.active_pid.take()
        };
        if let Some(pid) = pid {
            // Send SIGTERM cleanly to the child process.
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .await;
        }
        {
            let mut st = self.inner.lock().await;
            st.busy = false;
            st.orb_state = "idle".into();
            st.status_text.clear();
        }
        self.emit(json!({
            "type": "interrupted",
            "ts": Utc::now().to_rfc3339(),
        }));
        self.set_orb("idle", "", "").await;
        json!({ "ok": true })
    }
}

#[derive(Deserialize)]
struct SendReq {
    text: String,
    #[serde(default = "default_user_kind")]
    kind: String,
    #[serde(default)]
    event_type: String,
    engine: Option<String>,
    #[serde(default)]
    proactive: bool,
}

fn default_user_kind() -> String {
    "user".into()
}

#[derive(Deserialize)]
struct ConfigReq {
    engine: Option<String>,
    #[serde(default)]
    reset: bool,
}

pub async fn run() -> Result<(), String> {
    let socket_path = PathBuf::from(
        env::var("LEARN_TUTOR_SOCKET").unwrap_or_else(|_| "/run/learn-tutor/tutor.sock".into()),
    );
    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    if socket_path.exists() {
        let _ = std::fs::remove_file(&socket_path);
    }

    let daemon = Daemon::new()?;
    let app = Router::new()
        .route("/health", get(api_health))
        .route("/history", get(api_health))
        .route("/events", get(api_events))
        .route("/send", post(api_send))
        .route("/interrupt", post(api_interrupt))
        .route("/config", post(api_config))
        .with_state(daemon);

    let listener = UnixListener::bind(&socket_path)
        .map_err(|e| format!("bind {}: {e}", socket_path.display()))?;
    std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o660))
        .map_err(|e| format!("chmod {}: {e}", socket_path.display()))?;

    eprintln!("learn-tutor listening on {}", socket_path.display());
    axum::serve(listener, app)
        .await
        .map_err(|e| format!("serve learn-tutor: {e}"))
}

async fn api_health(State(d): State<Arc<Daemon>>) -> Json<Value> {
    Json(d.snapshot().await)
}

async fn api_interrupt(State(d): State<Arc<Daemon>>) -> Json<Value> {
    Json(d.interrupt().await)
}

async fn api_config(State(d): State<Arc<Daemon>>, Json(req): Json<ConfigReq>) -> Json<Value> {
    if d.inner.lock().await.busy {
        d.interrupt().await;
    }
    let (engine, sid) = {
        let mut st = d.inner.lock().await;
        if let Some(ref eng) = req.engine
            && ENGINES.iter().any(|e| e.id == eng)
        {
            st.engine = eng.clone();
        }
        if req.reset {
            let cur = st.engine.clone();
            st.sessions.remove(&cur);
            st.messages.clear();
            st.whisper.clear();
        }
        d.persist_locked(&st);
        let sid = st.sessions.get(&st.engine).cloned().unwrap_or_default();
        (st.engine.clone(), sid)
    };
    d.emit(json!({
        "type": "config",
        "engine": engine,
        "session_id": sid,
        "reset": req.reset,
        "ts": Utc::now().to_rfc3339(),
    }));
    Json(d.snapshot().await)
}

async fn api_send(State(d): State<Arc<Daemon>>, Json(req): Json<SendReq>) -> Response {
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "empty message" })),
        )
            .into_response();
    }

    let engine = {
        let mut st = d.inner.lock().await;
        if let Some(ref eng) = req.engine
            && ENGINES.iter().any(|e| e.id == eng)
        {
            st.engine = eng.clone();
            d.persist_locked(&st);
        }
        if req.proactive && st.busy {
            return Json(json!({ "ok": true, "skipped": "busy" })).into_response();
        }
        st.engine.clone()
    };

    let turn_id = Uuid::new_v4().simple().to_string()[..12].to_string();
    let ts = Utc::now().to_rfc3339();
    if req.kind == "user" {
        let display_text = if let Some(rest) = text.strip_prefix("[learn.su.is · ")
            && let Some((_, body)) = rest.split_once("]\n")
        {
            body.trim().to_string()
        } else {
            text.clone()
        };
        let msg = TutorMessage {
            id: Uuid::new_v4().simple().to_string()[..12].to_string(),
            role: "user".into(),
            text: display_text,
            engine: String::new(),
            event_type: String::new(),
            proactive: false,
            tools: Vec::new(),
            ts,
        };
        {
            let mut st = d.inner.lock().await;
            st.messages.push(msg.clone());
            d.persist_locked(&st);
        }
        d.emit(json!({ "type": "message", "message": msg }));
    } else {
        let preview: String = text.chars().take(240).collect();
        let ev = TutorMessage {
            id: Uuid::new_v4().simple().to_string()[..12].to_string(),
            role: "event".into(),
            text: preview,
            engine: String::new(),
            event_type: if req.event_type.is_empty() {
                "workspace".into()
            } else {
                req.event_type.clone()
            },
            proactive: req.proactive,
            tools: Vec::new(),
            ts,
        };
        {
            let mut st = d.inner.lock().await;
            st.messages.push(ev.clone());
            d.persist_locked(&st);
        }
        d.emit(json!({ "type": "workspace_event", "event": ev }));
    }

    let d_bg = Arc::clone(&d);
    let tid = turn_id.clone();
    tokio::spawn(async move {
        run_turn(d_bg, tid, text, req.proactive).await;
    });

    Json(json!({ "ok": true, "turn_id": turn_id, "engine": engine })).into_response()
}

async fn api_events(State(d): State<Arc<Daemon>>) -> Response {
    let mut rx = d.events_tx.subscribe();
    let init_line = {
        let st = d.inner.lock().await;
        format!(
            "{}\n",
            json!({
                "type": "status",
                "orb_state": st.orb_state,
                "status_text": st.status_text,
                "engine": st.engine,
                "ts": Utc::now().to_rfc3339(),
            })
        )
    };

    let (tx, mut out_rx) = tokio::sync::mpsc::channel::<Result<String, std::io::Error>>(128);
    tokio::spawn(async move {
        if tx.send(Ok(init_line)).await.is_err() {
            return;
        }
        let mut ping = tokio::time::interval(Duration::from_secs(20));
        ping.tick().await;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = ping.tick() => {
                    if tx.send(Ok("{\"type\":\"ping\"}\n".into())).await.is_err() {
                        break;
                    }
                }
                res = rx.recv() => match res {
                    Ok(line) => {
                        if tx.send(Ok(format!("{line}\n"))).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    let stream = futures_util::stream::poll_fn(move |cx| out_rx.poll_recv(cx));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn run_turn(d: Arc<Daemon>, turn_id: String, prompt: String, proactive: bool) {
    let _guard = d.turn_lock.lock().await;
    let spec = {
        let mut st = d.inner.lock().await;
        st.busy = true;
        st.whisper.clear();
        engine_spec(&st.engine)
    };
    d.set_orb(
        "thinking",
        if proactive {
            "Observing workspace…"
        } else {
            "Thinking…"
        },
        "",
    )
    .await;
    d.emit(json!({
        "type": "turn_start",
        "turn_id": turn_id,
        "proactive": proactive,
        "engine": spec.id,
        "ts": Utc::now().to_rfc3339(),
    }));

    let outcome = if spec.cli == "claude" {
        run_claude(&d, &turn_id, &prompt, spec).await
    } else {
        run_agy(&d, &turn_id, &prompt, spec).await
    };

    match outcome {
        Ok((reply, tools_used)) => {
            let trimmed = reply.trim().to_string();
            if !trimmed.is_empty() {
                let first_line: String = trimmed
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("")
                    .chars()
                    .take(150)
                    .collect();
                let msg = TutorMessage {
                    id: turn_id.clone(),
                    role: "assistant".into(),
                    text: trimmed,
                    engine: spec.id.into(),
                    event_type: String::new(),
                    proactive,
                    tools: tools_used,
                    ts: Utc::now().to_rfc3339(),
                };
                {
                    let mut st = d.inner.lock().await;
                    st.whisper = first_line.clone();
                    st.messages.push(msg.clone());
                    d.persist_locked(&st);
                }
                d.emit(json!({ "type": "message", "message": msg }));
                if proactive {
                    d.emit(json!({
                        "type": "whisper",
                        "text": first_line,
                        "turn_id": turn_id,
                        "ts": Utc::now().to_rfc3339(),
                    }));
                }
            }
            d.emit(json!({
                "type": "done",
                "turn_id": turn_id,
                "ts": Utc::now().to_rfc3339(),
            }));
        }
        Err(err) => {
            eprintln!("learn-tutor error ({}): {err}", spec.id);
            d.emit(json!({
                "type": "error",
                "turn_id": turn_id,
                "error": err,
                "ts": Utc::now().to_rfc3339(),
            }));
        }
    }

    {
        let mut st = d.inner.lock().await;
        st.active_pid = None;
        st.busy = false;
    }
    d.set_orb("idle", "", "").await;
}

async fn run_claude(
    d: &Arc<Daemon>,
    turn_id: &str,
    prompt: &str,
    spec: &EngineSpec,
) -> Result<(String, Vec<String>), String> {
    let mcp_cfg = d.write_claude_mcp_config()?;
    let sid = d
        .inner
        .lock()
        .await
        .sessions
        .get(spec.id)
        .cloned()
        .unwrap_or_default();

    let mut cmd = Command::new(&d.claude_bin);
    cmd.current_dir(&d.work_dir)
        .args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions",
            "--strict-mcp-config",
            "--mcp-config",
        ])
        .arg(&mcp_cfg)
        .args([
            "--model",
            spec.model,
            "--append-system-prompt",
            SOCRATIC_SYSTEM_PROMPT,
            "--disallowedTools",
            "Bash,Edit,Write,NotebookEdit,CronCreate,CronDelete,CronList,ScheduleWakeup,RemoteTrigger",
        ]);
    if !sid.is_empty() {
        cmd.args(["--resume", &sid]);
    }
    cmd.arg("--")
        .arg(prompt)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", d.claude_bin))?;
    {
        let mut st = d.inner.lock().await;
        st.active_pid = child.id();
    }

    let stdout = child.stdout.take().ok_or("missing claude stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let mut chunks = String::new();
    let mut final_result = String::new();
    let mut tools_used: Vec<String> = Vec::new();
    let mut new_sid = sid.clone();
    let mut speaking = false;

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(s) = ev["session_id"].as_str().filter(|s| !s.is_empty()) {
            new_sid = s.to_string();
        }
        match ev["type"].as_str().unwrap_or("") {
            "stream_event" => {
                let inner = &ev["event"];
                match inner["type"].as_str().unwrap_or("") {
                    "content_block_start" => {
                        let cb = &inner["content_block"];
                        match cb["type"].as_str().unwrap_or("") {
                            "tool_use" => {
                                let tname = cb["name"].as_str().unwrap_or("tool").to_string();
                                let label = friendly_tool_label(&tname);
                                if !tools_used.contains(&tname) {
                                    tools_used.push(tname.clone());
                                }
                                speaking = false;
                                d.set_orb("tool", &label, &tname).await;
                                d.emit(json!({
                                    "type": "tool",
                                    "turn_id": turn_id,
                                    "name": tname,
                                    "label": label,
                                    "ts": Utc::now().to_rfc3339(),
                                }));
                            }
                            "thinking" => {
                                speaking = false;
                                d.set_orb("thinking", "Reasoning…", "").await;
                            }
                            _ => {}
                        }
                    }
                    "content_block_delta" => {
                        let delta = &inner["delta"];
                        if delta["type"].as_str() == Some("text_delta")
                            && let Some(txt) = delta["text"].as_str()
                            && !txt.is_empty()
                        {
                            if !speaking {
                                speaking = true;
                                d.set_orb("speaking", "Responding…", "").await;
                            }
                            chunks.push_str(txt);
                            d.emit(json!({
                                "type": "delta",
                                "turn_id": turn_id,
                                "text": txt,
                            }));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                if let Some(arr) = ev["message"]["content"].as_array() {
                    for block in arr {
                        if block["type"].as_str() == Some("tool_use") {
                            let tname = block["name"].as_str().unwrap_or("tool").to_string();
                            if !tools_used.contains(&tname) {
                                tools_used.push(tname.clone());
                                let label = friendly_tool_label(&tname);
                                d.set_orb("tool", &label, &tname).await;
                                d.emit(json!({
                                    "type": "tool",
                                    "turn_id": turn_id,
                                    "name": tname,
                                    "label": label,
                                    "ts": Utc::now().to_rfc3339(),
                                }));
                            }
                        }
                    }
                }
            }
            "result" => {
                if ev["is_error"].as_bool() == Some(true) {
                    let msg = ev["result"]
                        .as_str()
                        .unwrap_or("Claude returned an error")
                        .to_string();
                    if msg.to_lowercase().contains("session")
                        || msg.to_lowercase().contains("resume")
                    {
                        let mut st = d.inner.lock().await;
                        st.sessions.remove(spec.id);
                        d.persist_locked(&st);
                    }
                    let _ = child.wait().await;
                    return Err(msg);
                }
                if let Some(r) = ev["result"].as_str().filter(|s| !s.trim().is_empty()) {
                    final_result = r.to_string();
                }
            }
            _ => {}
        }
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("wait claude: {e}"))?;
    if !new_sid.is_empty() {
        let mut st = d.inner.lock().await;
        st.sessions.insert(spec.id.into(), new_sid);
        d.persist_locked(&st);
    }
    if !output.status.success() && chunks.is_empty() && final_result.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !sid.is_empty()
            && (stderr.to_lowercase().contains("session")
                || stderr.to_lowercase().contains("not found"))
        {
            let mut st = d.inner.lock().await;
            st.sessions.remove(spec.id);
            d.persist_locked(&st);
        }
        return Err(if stderr.is_empty() {
            format!("claude exited with {}", output.status)
        } else {
            stderr
        });
    }
    Ok((
        if chunks.is_empty() {
            final_result
        } else {
            chunks
        },
        tools_used,
    ))
}

async fn run_agy(
    d: &Arc<Daemon>,
    turn_id: &str,
    prompt: &str,
    spec: &EngineSpec,
) -> Result<(String, Vec<String>), String> {
    let ws_dir = d.write_agy_workspace()?;
    let cid = d
        .inner
        .lock()
        .await
        .sessions
        .get(spec.id)
        .cloned()
        .unwrap_or_default();

    let settings_json = json!({
        "trustedWorkspaces": [
            ws_dir.to_string_lossy(),
            d.work_dir.to_string_lossy(),
        ]
    })
    .to_string();

    let mut cmd = Command::new(&d.agy_bin);
    cmd.current_dir(&ws_dir).args([
        "--output-format",
        "stream-json",
        "--dangerously-skip-permissions",
        "--settings",
        &settings_json,
    ]);
    if !spec.model.is_empty() {
        cmd.args(["--model", spec.model]);
    }
    if !cid.is_empty() {
        cmd.args(["--conversation", &cid]);
    }
    cmd.arg(format!("-p={prompt}"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", d.agy_bin))?;
    {
        let mut st = d.inner.lock().await;
        st.active_pid = child.id();
    }

    let stdout = child.stdout.take().ok_or("missing agy stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let mut chunks = String::new();
    let mut final_result = String::new();
    let mut tools_used: Vec<String> = Vec::new();
    let mut new_cid = cid.clone();
    let mut speaking = false;

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(c) = ev["conversation_id"].as_str().filter(|s| !s.is_empty()) {
            new_cid = c.to_string();
        }
        match ev["event"].as_str().unwrap_or("") {
            "step_update" => {
                let su = &ev["step_update"];
                if let Some(c) = su["conversation_id"].as_str().filter(|s| !s.is_empty()) {
                    new_cid = c.to_string();
                }
                let stype = su["step_type"].as_str().unwrap_or("");
                let state = su["state"].as_str().unwrap_or("");
                if (stype.contains("tool") || stype.contains("mcp")) && state == "ACTIVE" {
                    let raw_tool = su["tool_name"].as_str().unwrap_or(stype);
                    // Skip noisy MCP schema file reads in the visible tool pill list.
                    if raw_tool == "read_file"
                        && su["tool_info"]["parameters"]["Path"]
                            .as_str()
                            .is_some_and(|p| p.contains("/mcp/"))
                    {
                        d.set_orb("thinking", "Inspecting studio tools…", "").await;
                        continue;
                    }
                    let tname = if raw_tool == "call_mcp_tool" {
                        su["tool_info"]["parameters"]["ToolName"]
                            .as_str()
                            .unwrap_or(raw_tool)
                            .to_string()
                    } else {
                        raw_tool.to_string()
                    };
                    let label = friendly_tool_label(&tname);
                    if !tools_used.contains(&tname) {
                        tools_used.push(tname.clone());
                    }
                    speaking = false;
                    d.set_orb("tool", &label, &tname).await;
                    d.emit(json!({
                        "type": "tool",
                        "turn_id": turn_id,
                        "name": tname,
                        "label": label,
                        "ts": Utc::now().to_rfc3339(),
                    }));
                }
                if stype == "agent_response"
                    && let Some(td) = su["text_delta"].as_str()
                    && !td.is_empty()
                {
                    if !speaking {
                        speaking = true;
                        d.set_orb("speaking", "Responding…", "").await;
                    }
                    chunks.push_str(td);
                    d.emit(json!({
                        "type": "delta",
                        "turn_id": turn_id,
                        "text": td,
                    }));
                }
            }
            "result" => {
                let res = &ev["result"];
                if let Some(c) = res["conversation_id"].as_str().filter(|s| !s.is_empty()) {
                    new_cid = c.to_string();
                }
                if let Some(status) = res["status"].as_str()
                    && status != "SUCCESS"
                {
                    let err = res["error"].as_str().unwrap_or(status).to_string();
                    let _ = child.wait().await;
                    return Err(err);
                }
                if let Some(r) = res["response"].as_str().filter(|s| !s.trim().is_empty()) {
                    final_result = r.to_string();
                }
            }
            _ => {}
        }
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("wait agy: {e}"))?;
    if !new_cid.is_empty() {
        let mut st = d.inner.lock().await;
        st.sessions.insert(spec.id.into(), new_cid);
        d.persist_locked(&st);
    }
    if !output.status.success() && chunks.is_empty() && final_result.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("agy exited with {}", output.status)
        } else {
            stderr
        });
    }
    Ok((
        if chunks.is_empty() {
            final_result
        } else {
            chunks
        },
        tools_used,
    ))
}
