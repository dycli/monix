//! Stateless Streamable HTTP MCP server at `/mcp` on `NEWS_MCP_LISTEN`.
//! Mirrors the ship's `money` MCP pattern so Bridge/Libri can inspect the
//! Situation Desk, search articles, subscribe to feeds, manage watchlists,
//! ingest email newsletters, and post custom Situation Briefings.

use std::path::Path;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use chrono::Utc;
use serde_json::{Value, json};

use crate::App;
use crate::ingest::{
    discover_feed, estimate_reading_mins, fetch_and_extract_article, html_to_plain_text,
    http_agent, is_opt_in_confirmation, normalize_url, sanitize_html, truncate_chars,
};
use crate::store::{ItemFilter, NewItem, NewSource, Store, hash_guid};

const VERSIONS: &[&str] = &["2025-03-26", "2025-06-18", "2025-11-25", "2026-07-28"];

pub async fn post(State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes) -> Response {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Json(error(Value::Null, -32700, "parse error")).into_response();
    };
    let db_path = app.db_path.clone();
    match tokio::task::spawn_blocking(move || answer(&db_path, &msg)).await {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn answer(db_path: &Path, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg["method"].as_str()?;
    let params = &msg["params"];
    let result = match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call(db_path, params)),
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
        "serverInfo": { "name": "news", "version": env!("CARGO_PKG_VERSION") }
    })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tools() -> Value {
    json!([
        {
            "name": "news_situation",
            "description": "Snapshot of the Situation Monitor: counts, developing multi-source story clusters, top_signal (highest-signal unread items from the last 24h), watch hits, and live telemetry (markets, NH weather alerts, global quakes, HN top).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "news_search",
            "description": "Search or filter articles across all feeds, newsletters, wires, saved links, and briefings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "q": { "type": "string", "description": "Full-text search query (FTS5)." },
                    "kind": { "type": "string", "enum": ["all", "newsletter", "wire", "feed", "saved", "briefing"] },
                    "unread_only": { "type": "boolean" },
                    "watch_id": { "type": "integer" },
                    "sort": { "type": "string", "enum": ["newest", "oldest", "signal"] },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "news_read_item",
            "description": "Read the full text, metadata, and highlights of one article by id.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "integer" } }
            }
        },
        {
            "name": "news_add_source",
            "description": "Auto-discover and subscribe to any site, Substack, YouTube channel, or RSS/Atom/JSON feed URL.",
            "inputSchema": {
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "kind": { "type": "string", "enum": ["newsletter", "wire", "feed"] },
                    "category": { "type": "string" }
                }
            }
        },
        {
            "name": "news_save_url",
            "description": "Save any web article URL into the Saved Links reading queue with full readable text extracted.",
            "inputSchema": {
                "type": "object",
                "required": ["url"],
                "properties": { "url": { "type": "string" } }
            }
        },
        {
            "name": "news_post_briefing",
            "description": "Publish a custom Situation Briefing or digest (HTML or plain text) straight to the Situation Desk.",
            "inputSchema": {
                "type": "object",
                "required": ["title", "body_html"],
                "properties": {
                    "title": { "type": "string" },
                    "body_html": { "type": "string" },
                    "author": { "type": "string" }
                }
            }
        },
        {
            "name": "news_ingest_email",
            "description": "Ingest a newsletter email directly into news.su.is (auto-creates sender source, cleans HTML, flags opt-in confirmations).",
            "inputSchema": {
                "type": "object",
                "required": ["from_email", "subject"],
                "properties": {
                    "from_name": { "type": "string" },
                    "from_email": { "type": "string" },
                    "subject": { "type": "string" },
                    "html": { "type": "string" },
                    "text": { "type": "string" },
                    "message_id": { "type": "string" }
                }
            }
        }
    ])
}

fn call(db_path: &Path, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = &params["arguments"];
    let res = match name {
        "news_situation" => handle_situation(db_path),
        "news_search" => handle_search(db_path, args),
        "news_read_item" => handle_read_item(db_path, args),
        "news_add_source" => handle_add_source(db_path, args),
        "news_save_url" => handle_save_url(db_path, args),
        "news_post_briefing" => handle_post_briefing(db_path, args),
        "news_ingest_email" => handle_ingest_email(db_path, args),
        _ => Err(format!("unknown tool {name}")),
    };
    match res {
        Ok(val) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }]
        }),
        Err(msg) => json!({
            "isError": true,
            "content": [{ "type": "text", "text": msg }]
        }),
    }
}

fn handle_situation(db_path: &Path) -> Result<Value, String> {
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
    Ok(json!({
        "counts": store.counts().map_err(|e| e.to_string())?,
        "clusters": store.developing_clusters().map_err(|e| e.to_string())?,
        "top_signal": store.top_signal_items(15).map_err(|e| e.to_string())?,
        "watches": store.list_watches().map_err(|e| e.to_string())?,
        "telemetry": store.get_all_telemetry().map_err(|e| e.to_string())?
    }))
}

fn handle_search(db_path: &Path, args: &Value) -> Result<Value, String> {
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
    let items = store
        .list_items(&ItemFilter {
            q: args["q"].as_str().map(str::to_owned),
            kind: args["kind"].as_str().map(str::to_owned),
            unread_only: args["unread_only"].as_bool(),
            watch_id: args["watch_id"].as_i64(),
            sort: args["sort"].as_str().map(str::to_owned),
            limit: args["limit"].as_i64().or(Some(25)),
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "count": items.len(), "items": items }))
}

fn handle_read_item(db_path: &Path, args: &Value) -> Result<Value, String> {
    let id = args["id"].as_i64().ok_or("missing id")?;
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
    let item = store
        .get_item(id)
        .map_err(|e| e.to_string())?
        .ok_or("item not found")?;
    Ok(json!(item))
}

fn handle_add_source(db_path: &Path, args: &Value) -> Result<Value, String> {
    let url = args["url"].as_str().ok_or("missing url")?;
    let agent = http_agent();
    let discovered = discover_feed(&agent, url)?;
    let kind = args["kind"]
        .as_str()
        .unwrap_or(&discovered.suggested_kind)
        .to_owned();
    let category = args["category"].as_str().unwrap_or("General").to_owned();
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
    let id = store
        .add_source(&NewSource {
            title: discovered.title.clone(),
            url: discovered.feed_url.clone(),
            site_url: discovered.site_url.clone(),
            description: discovered.description.clone(),
            kind: kind.clone(),
            category,
            poll_minutes: if kind == "wire" { 15 } else { 30 },
            auto_expire_days: if kind == "wire" { 7 } else { 0 },
            priority: 1,
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "id": id, "discovered": discovered }))
}

fn handle_save_url(db_path: &Path, args: &Value) -> Result<Value, String> {
    let url = args["url"].as_str().ok_or("missing url")?;
    let clean_url = normalize_url(url)?;
    let agent = http_agent();
    let art = fetch_and_extract_article(&agent, &clean_url)?;
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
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
}

fn handle_post_briefing(db_path: &Path, args: &Value) -> Result<Value, String> {
    let title = args["title"].as_str().ok_or("missing title")?;
    let body_html = args["body_html"].as_str().ok_or("missing body_html")?;
    let author = args["author"].as_str().unwrap_or("Situation Desk");
    let clean = sanitize_html(body_html, "");
    let plain = html_to_plain_text(&clean);
    let now = Utc::now().to_rfc3339();
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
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
            guid: hash_guid(&["briefing", title, &now]),
            url: String::new(),
            title: title.to_owned(),
            author: author.to_owned(),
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
    Ok(json!({ "id": id, "title": title }))
}

fn handle_ingest_email(db_path: &Path, args: &Value) -> Result<Value, String> {
    let from_email = args["from_email"]
        .as_str()
        .ok_or("missing from_email")?
        .trim()
        .to_lowercase();
    let from_name = args["from_name"].as_str().unwrap_or(&from_email).trim();
    let subject = args["subject"].as_str().ok_or("missing subject")?.trim();
    let raw_html = args["html"].as_str().unwrap_or("");
    let raw_text = args["text"].as_str().unwrap_or("");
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
    let now = Utc::now().to_rfc3339();
    let guid = args["message_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| hash_guid(&[&from_email, subject, &now]));
    let store = Store::open(db_path).map_err(|e| e.to_string())?;
    let sid = store
        .ensure_virtual_source(
            &format!("mailto:{from_email}"),
            from_name,
            "newsletter",
            "Newsletters",
        )
        .map_err(|e| e.to_string())?;
    let (id, inserted) = store
        .upsert_item(&NewItem {
            source_id: sid,
            guid,
            url: String::new(),
            title: subject.to_owned(),
            author: from_name.to_owned(),
            summary: truncate_chars(&plain, 280),
            content_html: clean,
            content_text: plain.clone(),
            image_url: String::new(),
            media_url: String::new(),
            published_at: now,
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
}
