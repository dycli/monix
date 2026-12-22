//! Stateless Streamable HTTP MCP server at `/mcp` on `LEARN_MCP_LISTEN`.
//! Mirrors Water's `news`/`money` MCP pattern so Tutor (and Bridge) can inspect
//! live editor drafts and run output, focus items, push new labs/quizzes/rubrics,
//! run tests, and track skill mastery and course progress on `learn.su.is`.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};

use crate::App;
use crate::runner;
use crate::store::{
    ItemFile, RubricCriterion, Store, TestCaseSpec, UpsertCardInput, UpsertItemInput,
};

const VERSIONS: &[&str] = &["2025-03-26", "2025-06-18", "2025-11-25", "2026-07-28"];

pub async fn post(State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes) -> Response {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Json(error(Value::Null, -32700, "parse error")).into_response();
    };
    match answer(&app, &msg).await {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn answer(app: &Arc<App>, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg["method"].as_str()?;
    let params = &msg["params"];
    let result = match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call_tool(app, params).await),
        _ => Err(format!("no method {method}")),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(m) => error(id, -32601, &m),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    let version = if VERSIONS.contains(&asked) {
        asked
    } else {
        VERSIONS[VERSIONS.len() - 1]
    };
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "learn", "version": env!("CARGO_PKG_VERSION") }
    })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tools() -> Value {
    let mut list: Vec<Value> = json!([
        {
            "name": "learn_state",
            "description": "Snapshot of learn.su.is: active track, course, item, live code drafts, latest compiler/test output with diffs, active generative stage + widget state, inline code annotations, run prediction gate, recent live workspace events, learner misconceptions, skill mastery map, FSRS-6 review summary, and coach note. Call this first when coaching.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "course": { "type": "string", "description": "Optional course code (e.g. D286) to inspect instead of the active one." },
                    "item": { "type": "string", "description": "Optional item slug (e.g. lab04) to inspect." },
                    "include_stage_html": { "type": "boolean", "description": "Include raw HTML of the active custom stage (default false to save tokens)." }
                }
            }
        },
        {
            "name": "learn_list",
            "description": "List tracks, courses (with status and credits), and items (with pass status) in learn.su.is.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "track": { "type": "string", "description": "Optional track slug (defaults to active track)." },
                    "course": { "type": "string", "description": "Optional course code to include all items for." }
                }
            }
        },
        {
            "name": "learn_focus",
            "description": "Steer the learn.su.is workspace live: switch active track/course/item and/or set the Coach Note banner shown above the workbench.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "track": { "type": "string" },
                    "course": { "type": "string" },
                    "item": { "type": "string" },
                    "coach_note": { "type": "string", "description": "Short live coaching direction banner (empty string clears it)." }
                }
            }
        },
        {
            "name": "learn_upsert_item",
            "description": "Create or update a study item (code lab, quiz drill, rubric checklist, or study note) in any course on learn.su.is, optionally focusing it immediately.",
            "inputSchema": {
                "type": "object",
                "required": ["course", "slug", "title", "kind", "prompt_md"],
                "properties": {
                    "track": { "type": "string" },
                    "course": { "type": "string", "description": "Course code (e.g. D286, C959)." },
                    "slug": { "type": "string", "description": "Unique slug within course (e.g. drill-scanner-1)." },
                    "num": { "type": "string" },
                    "short_label": { "type": "string" },
                    "title": { "type": "string" },
                    "kind": { "type": "string", "enum": ["code", "quiz", "rubric", "note"] },
                    "language": { "type": "string", "enum": ["java", "python", "bash"] },
                    "skill": { "type": "string" },
                    "prompt_md": { "type": "string" },
                    "main_class": { "type": "string" },
                    "files": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["name", "editable", "content"],
                            "properties": {
                                "name": { "type": "string" },
                                "editable": { "type": "boolean" },
                                "content": { "type": "string" }
                            }
                        }
                    },
                    "tests": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["name", "input", "expected"],
                            "properties": {
                                "name": { "type": "string" },
                                "input": { "type": "string" },
                                "expected": { "type": "string" }
                            }
                        }
                    },
                    "rubric": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["id", "title"],
                            "properties": {
                                "id": { "type": "string" },
                                "title": { "type": "string" },
                                "detail": { "type": "string" },
                                "done": { "type": "boolean" },
                                "note": { "type": "string" }
                            }
                        }
                    },
                    "sort_order": { "type": "integer" },
                    "focus": { "type": "boolean", "description": "Focus this item immediately on learn.su.is." },
                    "coach_note": { "type": "string" }
                }
            }
        },
        {
            "name": "learn_run",
            "description": "Compile and run tests (or custom stdin) for the active or named code item using the real OpenJDK 21 / Python / Bash runner, recording the result live to learn.su.is.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "course": { "type": "string" },
                    "item": { "type": "string" },
                    "mode": { "type": "string", "enum": ["test", "run"] },
                    "stdin": { "type": "string" }
                }
            }
        },
        {
            "name": "learn_update_progress",
            "description": "Update Socratic skill mastery (0-5 + note), mark an item passed/unpassed, or update a course's status (active|queued|completed) or target deadline (YYYY-MM-DD).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "course": { "type": "string" },
                    "course_status": { "type": "string", "enum": ["active", "queued", "completed"] },
                    "course_target_date": { "type": "string", "description": "Per-course target date YYYY-MM-DD (empty string clears)." },
                    "item": { "type": "string" },
                    "passed": { "type": "boolean" },
                    "skills": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["name", "level"],
                            "properties": {
                                "name": { "type": "string" },
                                "level": { "type": "integer", "minimum": 0, "maximum": 5 },
                                "note": { "type": "string" }
                            }
                        }
                    }
                }
            }
        },
        {
            "name": "learn_upsert_course",
            "description": "Create or update a learning track and/or course on learn.su.is so the platform can expand to any new topic beyond WGU.",
            "inputSchema": {
                "type": "object",
                "required": ["track_slug"],
                "properties": {
                    "track_slug": { "type": "string" },
                    "track_title": { "type": "string" },
                    "track_subtitle": { "type": "string" },
                    "goal_text": { "type": "string" },
                    "target_date": { "type": "string" },
                    "progress_total": { "type": "integer" },
                    "progress_unit": { "type": "string" },
                    "course_code": { "type": "string" },
                    "course_title": { "type": "string" },
                    "course_kind": { "type": "string", "enum": ["coding", "oa", "pa", "math", "general"] },
                    "credits": { "type": "integer" },
                    "status": { "type": "string", "enum": ["active", "queued", "completed"] },
                    "sort_order": { "type": "integer" },
                    "summary": { "type": "string" },
                    "course_target_date": { "type": "string", "description": "Per-course target date YYYY-MM-DD (empty string clears)." }
                }
            }
        },
        {
            "name": "learn_upsert_cards",
            "description": "Create or update one or more FSRS-6 active-recall flashcards (recall, cloze with {{c1::answer::hint}}, code_predict, or feynman) for a course. Updates preserve existing spaced-repetition scheduling state. Use this whenever a mistake, misconception, or exam trap should become permanent memory.",
            "inputSchema": {
                "type": "object",
                "required": ["course", "cards"],
                "properties": {
                    "course": { "type": "string", "description": "Course code (e.g. D286, C959)." },
                    "cards": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["front_md", "back_md"],
                            "properties": {
                                "slug": { "type": "string", "description": "Stable slug within course (optional; auto-generated if omitted)." },
                                "skill": { "type": "string", "description": "Skill name matching the course skill map." },
                                "card_kind": { "type": "string", "enum": ["recall", "cloze", "code_predict", "feynman"] },
                                "front_md": { "type": "string" },
                                "back_md": { "type": "string" },
                                "hint_md": { "type": "string" },
                                "tags": { "type": "array", "items": { "type": "string" } },
                                "source_item_slug": { "type": "string" }
                            }
                        }
                    }
                }
            }
        },
        {
            "name": "learn_list_cards",
            "description": "List FSRS-6 flashcards and memory analytics (due queue, leeches, low-retrievability cards, or full deck) for a course or across all courses.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "course": { "type": "string", "description": "Optional course code; omit or pass 'all' for cross-course interleaved queue." },
                    "filter": { "type": "string", "enum": ["due", "all", "leeches", "new", "cram"] },
                    "skill": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "learn_review_card",
            "description": "Record an FSRS-6 review grade (1=Again, 2=Hard, 3=Good, 4=Easy) for a flashcard after evaluating the student's recall or Feynman explanation.",
            "inputSchema": {
                "type": "object",
                "required": ["card_id", "rating"],
                "properties": {
                    "card_id": { "type": "integer" },
                    "rating": { "type": "integer", "minimum": 1, "maximum": 4 },
                    "user_answer": { "type": "string" }
                }
            }
        },
        {
            "name": "learn_delete_card",
            "description": "Delete a flashcard permanently, or suspend/unsuspend it from FSRS review queues.",
            "inputSchema": {
                "type": "object",
                "required": ["card_id"],
                "properties": {
                    "card_id": { "type": "integer" },
                    "suspend": { "type": "boolean", "description": "If set, toggles suspension instead of deleting." }
                }
            }
        }
    ])
    .as_array()
    .cloned()
    .unwrap_or_default();
    list.extend([
        json!({
            "name": "learn_stage_set",
            "description": "Materialize or hot-update a bespoke interactive HTML/CSS/SVG/JS learning stage right in learn.su.is (sandboxed iframe with studio CSS variables and window.learn.emit(action, payload, {notify:true}) / window.learn.ask(prompt) bridge). Use layout='split' alongside the code editor or layout='replace' for full-canvas interactive simulations, diagrams, proofs, bug hunts, or annotated texts.",
            "inputSchema": {
                "type": "object",
                "required": ["title", "html"],
                "properties": {
                    "title": { "type": "string" },
                    "subtitle": { "type": "string" },
                    "layout": { "type": "string", "enum": ["replace", "split"] },
                    "html": { "type": "string", "description": "Self-contained HTML/CSS/JS fragment rendered inside the live stage sandbox." },
                    "state": { "type": "object", "description": "Optional initial JSON state exposed as window.learn.state." }
                }
            }
        }),
        json!({
            "name": "learn_stage_clear",
            "description": "Clear the active custom interactive stage and return to the standard lab/cards workspace.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "learn_annotate",
            "description": "Pin inline Socratic callouts directly onto specific line numbers in the student's code editor (pass an empty array to clear all annotations).",
            "inputSchema": {
                "type": "object",
                "required": ["annotations"],
                "properties": {
                    "annotations": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["line", "text"],
                            "properties": {
                                "file": { "type": "string", "description": "Filename (e.g. LabProgram.java); omit for active file." },
                                "line": { "type": "integer", "minimum": 1 },
                                "tone": { "type": "string", "enum": ["socratic", "warn", "praise"] },
                                "text": { "type": "string" }
                            }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "learn_gate",
            "description": "Arm or clear a Predict-Before-Run gate on the code editor so hitting Run prompts the student to predict output/behavior before seeing compiler results.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "The prediction question to ask before running." },
                    "hint": { "type": "string" },
                    "clear": { "type": "boolean", "description": "Set true to disarm the gate." }
                }
            }
        }),
        json!({
            "name": "learn_misconception",
            "description": "Record or resolve a persistent learner misconception or learning-style observation so you remember what trips Dylan up and what visuals/analogies work best across sessions.",
            "inputSchema": {
                "type": "object",
                "required": ["topic"],
                "properties": {
                    "topic": { "type": "string" },
                    "note": { "type": "string" },
                    "resolved": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "learn_append_block",
            "description": "Append a new live block to the bottom of Dylan's infinite-scrolling learning stream (like a bespoke living zyBooks). Kinds: 'concept' (crisp explanation/example in body_md), 'interactive' (payload.html self-contained interactive visual/sim with auto-height + window.learn.emit), 'question' (inline Socratic check: payload.mode='choice'|'text', payload.choices=[{id,label,correct?}], payload.placeholder), 'code' (live runnable Java/Python/Bash terminal right in the scroll: either payload.item_slug to embed an existing lab like 'lab13', OR bespoke payload.{language,main_class,files:[{name,editable,content}],tests:[{name,input,expected}],annotations:[{file?,line,tone,text}],gate?:{question,hint}}), 'card' (embed an FSRS-6 card by payload.card_id), or 'divider' (chapter break).",
            "inputSchema": {
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": { "type": "string", "enum": ["concept", "interactive", "question", "code", "card", "divider"] },
                    "title": { "type": "string" },
                    "body_md": { "type": "string" },
                    "payload": { "type": "object" },
                    "course": { "type": "string", "description": "Optional course code; defaults to active course." }
                }
            }
        }),
        json!({
            "name": "learn_update_block",
            "description": "Update an existing stream block in-place (e.g. add inline code annotations, mark status='done', patch interactive HTML, or add feedback).",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "body_md": { "type": "string" },
                    "payload": { "type": "object" },
                    "status": { "type": "string", "enum": ["active", "done", "flagged"] }
                }
            }
        }),
        json!({
            "name": "learn_clear_stream",
            "description": "Clear all blocks in the current course's infinite scroll to start a fresh chapter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "course": { "type": "string" }
                }
            }
        }),
    ]);
    Value::Array(list)
}

async fn call_tool(app: &Arc<App>, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let outcome: Result<Value, String> = match name {
        "learn_state" => handle_state(app, &args).await,
        "learn_list" => handle_list(app, &args).await,
        "learn_focus" => handle_focus(app, &args).await,
        "learn_upsert_item" => handle_upsert_item(app, &args).await,
        "learn_run" => handle_run(app, &args).await,
        "learn_update_progress" => handle_update_progress(app, &args).await,
        "learn_upsert_course" => handle_upsert_course(app, &args).await,
        "learn_upsert_cards" => handle_upsert_cards(app, &args).await,
        "learn_list_cards" => handle_list_cards(app, &args).await,
        "learn_review_card" => handle_review_card(app, &args).await,
        "learn_delete_card" => handle_delete_card(app, &args).await,
        "learn_stage_set" => handle_stage_set(app, &args).await,
        "learn_stage_clear" => handle_stage_clear(app).await,
        "learn_annotate" => handle_annotate(app, &args).await,
        "learn_gate" => handle_gate(app, &args).await,
        "learn_misconception" => handle_misconception(app, &args).await,
        "learn_append_block" => handle_append_block(app, &args).await,
        "learn_update_block" => handle_update_block(app, &args).await,
        "learn_clear_stream" => handle_clear_stream(app, &args).await,
        _ => Err(format!("unknown tool: {name}")),
    };

    match outcome {
        Ok(val) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()) }],
            "isError": false
        }),
        Err(err) => json!({
            "content": [{ "type": "text", "text": err }],
            "isError": true
        }),
    }
}

async fn handle_state(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let snap = store.snapshot()?;
        let course_arg = args["course"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let item_arg = args["item"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let target_course = if let Some(code) = course_arg {
            store.get_course_by_code(code)?
        } else {
            snap["active_course"]
                .as_object()
                .and_then(|o| o.get("code"))
                .and_then(|v| v.as_str())
                .and_then(|c| store.get_course_by_code(c).ok().flatten())
        };

        let target_item = if let Some(ref c) = target_course {
            if let Some(slug) = item_arg {
                store.get_item_by_slug(c.id, slug)?
            } else {
                let active_slug = store.get_kv("active_item")?.unwrap_or_default();
                store.get_item_by_slug(c.id, &active_slug)?.or_else(|| {
                    store
                        .list_items(c.id)
                        .ok()
                        .and_then(|v| v.into_iter().next())
                })
            }
        } else {
            None
        };

        let (merged_files, latest_run) = if let Some(ref it) = target_item {
            (Some(store.merged_files(it)?), store.latest_run(it.id)?)
        } else {
            (None, None)
        };

        let skills = if let Some(ref c) = target_course {
            store.list_skills(c.id)?
        } else {
            Vec::new()
        };
        let review_summary = store.review_analytics(target_course.as_ref().map(|c| c.id))?;

        let include_stage_html = args["include_stage_html"].as_bool().unwrap_or(false);
        let stage_view = snap["stage"].as_object().map(|obj| {
            let mut m = obj.clone();
            if !include_stage_html {
                m.remove("html");
            }
            Value::Object(m)
        });

        let blocks_raw = store.list_blocks(target_course.as_ref().map(|c| c.id))?;
        let blocks_summary: Vec<Value> = blocks_raw
            .iter()
            .rev()
            .take(16)
            .rev()
            .map(|b| {
                let mut payload_compact = b.payload.clone();
                if let Some(obj) = payload_compact.as_object_mut()
                    && obj.contains_key("html")
                {
                    obj.insert("html".into(), json!("<omitted>"));
                }
                json!({
                    "id": b.id,
                    "seq": b.seq,
                    "kind": b.kind,
                    "title": b.title,
                    "body_md": b.body_md,
                    "status": b.status,
                    "payload": payload_compact,
                    "response": b.response,
                })
            })
            .collect();

        Ok(json!({
            "active_track": snap["active_track"],
            "course": target_course,
            "item": target_item,
            "current_files": merged_files,
            "latest_run": latest_run,
            "skills": skills,
            "review_summary": review_summary,
            "all_due_count": snap["all_due_count"],
            "active_card": snap["active_card"],
            "active_card_draft": snap["active_card_draft"],
            "coach_note": snap["coach_note"],
            "stream_blocks": blocks_summary,
            "stage": stage_view,
            "annotations": snap["annotations"],
            "gate": snap["gate"],
            "presence": snap["presence"],
            "recent_events": snap["recent_events"],
            "misconceptions": snap["misconceptions"],
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn handle_stage_set(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let title = args["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("title required")?
        .to_string();
    let html = args["html"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("html required")?
        .to_string();
    let subtitle = args["subtitle"].as_str().unwrap_or("").to_string();
    let layout = args["layout"].as_str().unwrap_or("replace").to_string();
    let state = args.get("state").cloned().unwrap_or_else(|| json!({}));
    let state_dir = app.state_dir.clone();
    let stage = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let st = store.set_stage(&title, &subtitle, &layout, &html, state)?;
        let _ = store.log_event(
            "stage_set",
            &format!("Tutor launched stage: {title} ({layout})"),
            &json!({ "title": title, "layout": layout }),
        );
        Ok::<_, String>(st)
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("stage");
    Ok(json!({
        "ok": true,
        "id": stage["id"],
        "title": stage["title"],
        "layout": stage["layout"],
    }))
}

async fn handle_stage_clear(app: &Arc<App>) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    tokio::task::spawn_blocking(move || Store::open(&state_dir)?.clear_stage())
        .await
        .map_err(|e| e.to_string())??;
    app.notify_workspace("stage");
    Ok(json!({ "ok": true }))
}

async fn handle_annotate(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let list = args["annotations"]
        .as_array()
        .cloned()
        .ok_or("annotations array required")?;
    let state_dir = app.state_dir.clone();
    let saved = tokio::task::spawn_blocking(move || Store::open(&state_dir)?.set_annotations(list))
        .await
        .map_err(|e| e.to_string())??;
    app.notify_workspace("annotations");
    Ok(json!({ "ok": true, "count": saved.len(), "annotations": saved }))
}

async fn handle_gate(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let clear = args["clear"].as_bool().unwrap_or(false);
    let question = args["question"].as_str().unwrap_or("").trim().to_string();
    let hint = args["hint"].as_str().unwrap_or("").trim().to_string();
    let state_dir = app.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        if clear || question.is_empty() {
            store.clear_gate()?;
            Ok::<_, String>(json!({ "ok": true, "gate": null }))
        } else {
            let g = store.set_gate(&question, &hint)?;
            Ok(json!({ "ok": true, "gate": g }))
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("gate");
    Ok(res)
}

async fn handle_misconception(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let topic = args["topic"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("topic required")?
        .to_string();
    let note = args["note"].as_str().unwrap_or("").to_string();
    let resolved = args["resolved"].as_bool().unwrap_or(false);
    let state_dir = app.state_dir.clone();
    let list = tokio::task::spawn_blocking(move || {
        Store::open(&state_dir)?.upsert_misconception(&topic, &note, resolved)
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("misconceptions");
    Ok(json!({ "ok": true, "misconceptions": list }))
}

async fn handle_list(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let tracks = store.list_tracks()?;
        let track_slug = args["track"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| store.get_kv("active_track").ok().flatten())
            .unwrap_or_else(|| "wgu-bscs".into());
        let courses = if let Some(t) = store.get_track_by_slug(&track_slug)? {
            store.list_courses(t.id)?
        } else {
            Vec::new()
        };
        let items = if let Some(code) = args["course"].as_str().filter(|s| !s.is_empty()) {
            if let Some(c) = store.get_course_by_code(code)? {
                store
                    .list_items(c.id)?
                    .into_iter()
                    .map(|it| {
                        json!({
                            "slug": it.slug,
                            "num": it.num,
                            "title": it.title,
                            "kind": it.kind,
                            "skill": it.skill,
                            "passed": it.passed,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        Ok(json!({
            "tracks": tracks,
            "courses": courses,
            "items": items,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn handle_focus(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        if let Some(track) = args["track"].as_str().filter(|s| !s.is_empty()) {
            store.set_kv("active_track", track)?;
        }
        if let Some(course) = args["course"].as_str().filter(|s| !s.is_empty()) {
            store.set_kv("active_course", course)?;
        }
        if let Some(item) = args["item"].as_str().filter(|s| !s.is_empty()) {
            store.set_kv("active_item", item)?;
        }
        if let Some(note) = args["coach_note"].as_str() {
            store.set_kv("coach_note", note)?;
        }
        Ok::<Value, String>(json!({
            "ok": true,
            "active_track": store.get_kv("active_track")?.unwrap_or_default(),
            "active_course": store.get_kv("active_course")?.unwrap_or_default(),
            "active_item": store.get_kv("active_item")?.unwrap_or_default(),
            "coach_note": store.get_kv("coach_note")?.unwrap_or_default(),
        }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("focus");
    Ok(res)
}

async fn handle_upsert_item(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_code = args["course"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("course is required")?
            .to_string();
        let slug = args["slug"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("slug is required")?
            .to_string();
        let title = args["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("title is required")?
            .to_string();
        let kind = args["kind"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("kind is required")?
            .to_string();
        let prompt_md = args["prompt_md"].as_str().unwrap_or("").to_string();

        let files: Option<Vec<ItemFile>> = args
            .get("files")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let tests: Option<Vec<TestCaseSpec>> = args
            .get("tests")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let rubric: Option<Vec<RubricCriterion>> = args
            .get("rubric")
            .and_then(|v| serde_json::from_value(v.clone()).ok());

        let item = store.upsert_item(&UpsertItemInput {
            track_slug: args["track"].as_str().map(str::to_string),
            course_code: course_code.clone(),
            slug: slug.clone(),
            num: args["num"].as_str().map(str::to_string),
            short_label: args["short_label"].as_str().map(str::to_string),
            title,
            kind,
            language: args["language"].as_str().map(str::to_string),
            skill: args["skill"].as_str().map(str::to_string),
            prompt_md,
            main_class: args["main_class"].as_str().map(str::to_string),
            files,
            tests,
            rubric,
            meta: args.get("meta").cloned(),
            sort_order: args["sort_order"].as_i64(),
        })?;
        store.mirror_item_files_to_disk(item.id)?;
        if args["focus"].as_bool().unwrap_or(false) {
            store.set_kv("active_course", &course_code)?;
            store.set_kv("active_item", &slug)?;
        }
        if let Some(note) = args["coach_note"].as_str() {
            store.set_kv("coach_note", note)?;
        }
        Ok::<Value, String>(json!({ "ok": true, "item": item }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("item");
    Ok(res)
}

async fn handle_run(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let course_arg = args["course"].as_str().map(str::to_string);
    let item_arg = args["item"].as_str().map(str::to_string);
    let mode = args["mode"].as_str().unwrap_or("test").to_string();
    let stdin = args["stdin"].as_str().unwrap_or("").to_string();

    let (item, files) = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_code = course_arg
            .filter(|s| !s.is_empty())
            .or_else(|| store.get_kv("active_course").ok().flatten())
            .unwrap_or_else(|| "D286".into());
        let course = store
            .get_course_by_code(&course_code)?
            .ok_or_else(|| format!("course not found: {course_code}"))?;
        let slug = item_arg
            .filter(|s| !s.is_empty())
            .or_else(|| store.get_kv("active_item").ok().flatten())
            .unwrap_or_default();
        let item = store
            .get_item_by_slug(course.id, &slug)?
            .ok_or_else(|| format!("item not found: {slug}"))?;
        let files = store.merged_files(&item)?;
        Ok::<_, String>((item, files))
    })
    .await
    .map_err(|e| e.to_string())??;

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
    let item_id = item.id;
    let outcome_clone = outcome.clone();
    let record = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir2)?;
        store.record_run(
            item_id,
            &outcome_clone.mode,
            outcome_clone.ok,
            outcome_clone.duration_ms,
            &outcome_clone.summary,
            &outcome_clone.output,
        )
    })
    .await
    .map_err(|e| e.to_string())??;

    app.notify_workspace("run");
    Ok(json!({ "ok": record.ok, "run": record }))
}

async fn handle_update_progress(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_code = args["course"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| store.get_kv("active_course").ok().flatten())
            .unwrap_or_else(|| "D286".into());
        let course = store
            .get_course_by_code(&course_code)?
            .ok_or_else(|| format!("course not found: {course_code}"))?;

        if let Some(status) = args["course_status"].as_str().filter(|s| !s.is_empty()) {
            store.set_course_status(&course.code, status)?;
        }
        if let Some(target_date) = args["course_target_date"].as_str() {
            store.set_course_target_date(&course.code, target_date)?;
        }
        if let Some(passed) = args["passed"].as_bool() {
            let slug = args["item"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| store.get_kv("active_item").ok().flatten())
                .unwrap_or_default();
            if let Some(item) = store.get_item_by_slug(course.id, &slug)? {
                store.set_item_passed(item.id, passed)?;
            }
        }
        if let Some(skills) = args["skills"].as_array() {
            for (idx, s) in skills.iter().enumerate() {
                if let (Some(name), Some(level)) = (s["name"].as_str(), s["level"].as_i64()) {
                    let note = s["note"].as_str().unwrap_or("");
                    store.upsert_skill(course.id, name, level, note, (idx + 1) as i64)?;
                }
            }
        }
        Ok::<Value, String>(json!({
            "ok": true,
            "course": store.get_course_by_code(&course.code)?,
            "skills": store.list_skills(course.id)?,
        }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("progress");
    Ok(res)
}

async fn handle_upsert_course(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let track_slug = args["track_slug"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("track_slug is required")?;
        let existing_track = store.get_track_by_slug(track_slug)?;
        let track = store.upsert_track(
            track_slug,
            args["track_title"]
                .as_str()
                .or_else(|| existing_track.as_ref().map(|t| t.title.as_str()))
                .unwrap_or(track_slug),
            args["track_subtitle"]
                .as_str()
                .or_else(|| existing_track.as_ref().map(|t| t.subtitle.as_str()))
                .unwrap_or(""),
            args["goal_text"]
                .as_str()
                .or_else(|| existing_track.as_ref().map(|t| t.goal_text.as_str()))
                .unwrap_or(""),
            args["target_date"]
                .as_str()
                .or_else(|| existing_track.as_ref().map(|t| t.target_date.as_str()))
                .unwrap_or(""),
            existing_track.as_ref().map(|t| t.base_done).unwrap_or(0),
            args["progress_total"]
                .as_i64()
                .or_else(|| existing_track.as_ref().map(|t| t.progress_total))
                .unwrap_or(0),
            args["progress_unit"]
                .as_str()
                .or_else(|| existing_track.as_ref().map(|t| t.progress_unit.as_str()))
                .unwrap_or("items"),
            existing_track.as_ref().map(|t| t.sort_order).unwrap_or(50),
        )?;
        let course = if let Some(code) = args["course_code"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        {
            let existing = store.get_course_by_code(code)?;
            let mut updated = store.upsert_course(
                track.id,
                code,
                args["course_title"]
                    .as_str()
                    .or_else(|| existing.as_ref().map(|c| c.title.as_str()))
                    .unwrap_or(code),
                args["course_kind"]
                    .as_str()
                    .or_else(|| existing.as_ref().map(|c| c.kind.as_str()))
                    .unwrap_or("general"),
                args["credits"]
                    .as_i64()
                    .or_else(|| existing.as_ref().map(|c| c.credits))
                    .unwrap_or(0),
                args["status"]
                    .as_str()
                    .or_else(|| existing.as_ref().map(|c| c.status.as_str()))
                    .unwrap_or("active"),
                args["sort_order"]
                    .as_i64()
                    .or_else(|| existing.as_ref().map(|c| c.sort_order))
                    .unwrap_or(50),
                args["summary"]
                    .as_str()
                    .or_else(|| existing.as_ref().map(|c| c.summary.as_str()))
                    .unwrap_or(""),
                "",
                args["course_target_date"]
                    .as_str()
                    .or_else(|| existing.as_ref().map(|c| c.target_date.as_str()))
                    .unwrap_or(""),
            )?;
            if let Some(raw_date) = args["course_target_date"].as_str()
                && raw_date.trim().is_empty()
            {
                updated = store.set_course_target_date(code, "")?;
            }
            Some(updated)
        } else {
            None
        };
        Ok::<Value, String>(json!({ "ok": true, "track": track, "course": course }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("course");
    Ok(res)
}

async fn handle_upsert_cards(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_code = args["course"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("course is required")?
            .to_string();
        let arr = args["cards"].as_array().ok_or("cards array is required")?;
        if arr.is_empty() {
            return Err("cards array must not be empty".into());
        }
        let mut saved = Vec::with_capacity(arr.len());
        for c in arr {
            let front_md = c["front_md"]
                .as_str()
                .ok_or("each card requires front_md")?
                .to_string();
            let back_md = c["back_md"]
                .as_str()
                .ok_or("each card requires back_md")?
                .to_string();
            let tags: Option<Vec<String>> = c.get("tags").and_then(|v| {
                v.as_array().map(|xs| {
                    xs.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
            });
            let card = store.upsert_card(&UpsertCardInput {
                course_code: course_code.clone(),
                slug: c["slug"].as_str().map(str::to_string),
                skill: c["skill"].as_str().map(str::to_string),
                card_kind: c["card_kind"].as_str().map(str::to_string),
                front_md,
                back_md,
                hint_md: c["hint_md"].as_str().map(str::to_string),
                tags,
                source_item_slug: c["source_item_slug"].as_str().map(str::to_string),
            })?;
            saved.push(card);
        }
        let cid = saved.first().map(|c| c.course_id);
        let summary = store.review_analytics(cid)?;
        Ok::<Value, String>(json!({
            "ok": true,
            "count": saved.len(),
            "cards": saved,
            "summary": summary,
        }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("cards");
    Ok(res)
}

async fn handle_list_cards(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_arg = args["course"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let course_id = match course_arg {
            None | Some("all") => None,
            Some(code) => Some(
                store
                    .get_course_by_code(code)?
                    .ok_or_else(|| format!("course not found: {code}"))?
                    .id,
            ),
        };
        let filter = args["filter"].as_str().unwrap_or("due");
        let skill = args["skill"].as_str();
        let limit = args["limit"].as_u64().unwrap_or(50) as usize;
        let cards = store.list_cards(course_id, filter, skill, limit)?;
        let summary = store.review_analytics(course_id)?;
        Ok::<Value, String>(json!({
            "count": cards.len(),
            "cards": cards,
            "summary": summary,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn handle_review_card(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let card_id = args["card_id"].as_i64().ok_or("card_id is required")?;
        let rating = args["rating"].as_i64().ok_or("rating (1..4) is required")?;
        let user_answer = args["user_answer"].as_str().unwrap_or("");
        let result = store.review_card(card_id, rating, 0, user_answer)?;
        let summary = store.review_analytics(Some(result.card.course_id))?;
        Ok::<Value, String>(json!({
            "ok": true,
            "result": result,
            "summary": summary,
        }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("review");
    Ok(res)
}

async fn handle_delete_card(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let card_id = args["card_id"].as_i64().ok_or("card_id is required")?;
        if let Some(suspend) = args["suspend"].as_bool() {
            let card = store.set_card_suspended(card_id, suspend)?;
            Ok::<Value, String>(json!({ "ok": true, "card": card }))
        } else {
            let deleted = store.delete_card(card_id)?;
            Ok::<Value, String>(json!({ "ok": deleted, "deleted_id": card_id }))
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("cards");
    Ok(res)
}

async fn handle_append_block(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let kind = args["kind"].as_str().unwrap_or("concept");
        let mut title = args["title"].as_str().unwrap_or("").to_string();
        let mut body_md = args["body_md"].as_str().unwrap_or("").to_string();
        let mut payload = args.get("payload").cloned().unwrap_or_else(|| json!({}));

        let course_id = if let Some(code) = args["course"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            store.get_course_by_code(code)?.map(|c| c.id)
        } else {
            let snap = store.snapshot()?;
            snap["active_course"]["id"].as_i64()
        };

        // Convenience: hydrate a `code` block directly from an existing curriculum item_slug!
        if kind == "code"
            && let Some(slug) = payload["item_slug"].as_str().filter(|s| !s.is_empty())
            && let Some(cid) = course_id
            && let Some(item) = store.get_item_by_slug(cid, slug)?
        {
            let drafts = store.get_drafts(item.id)?;
            if title.is_empty() {
                title = item.title.clone();
            }
            if body_md.is_empty() {
                body_md = item.prompt_md.clone();
            }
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
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("item_id".into(), json!(item.id));
                obj.entry("language")
                    .or_insert_with(|| json!(item.language));
                obj.entry("main_class")
                    .or_insert_with(|| json!(item.main_class));
                obj.entry("files")
                    .or_insert_with(|| Value::Array(files_val));
                obj.entry("tests").or_insert_with(|| json!(item.tests));
            }
        }

        // Convenience: hydrate a `card` block from an existing FSRS-6 card_id!
        if kind == "card"
            && let Some(card_id) = payload["card_id"].as_i64()
            && let Some(card) = store.get_card(card_id)?
        {
            if title.is_empty() {
                title = format!("Active Recall · {}", card.skill);
            }
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("card".into(), json!(card));
            }
        }

        let block = store.append_block(course_id, kind, &title, &body_md, payload)?;
        Ok::<Value, String>(json!({ "ok": true, "block": block }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("blocks");
    Ok(res)
}

async fn handle_update_block(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let id = args["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("id is required")?;
        let block = store.update_block(
            id,
            args["title"].as_str(),
            args["body_md"].as_str(),
            args.get("payload").cloned(),
            args["status"].as_str(),
        )?;
        Ok::<Value, String>(json!({ "ok": true, "block": block }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("blocks");
    Ok(res)
}

async fn handle_clear_stream(app: &Arc<App>, args: &Value) -> Result<Value, String> {
    let state_dir = app.state_dir.clone();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state_dir)?;
        let course_id = if let Some(code) = args["course"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            store.get_course_by_code(code)?.map(|c| c.id)
        } else {
            let snap = store.snapshot()?;
            snap["active_course"]["id"].as_i64()
        };
        store.clear_blocks(course_id)?;
        Ok::<Value, String>(json!({ "ok": true }))
    })
    .await
    .map_err(|e| e.to_string())??;
    app.notify_workspace("blocks");
    Ok(res)
}
