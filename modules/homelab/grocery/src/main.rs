mod ai;
mod db;

use ai::{AiClient, ai_recipes_to_db};
use db::Db;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const INDEX_HTML: &str = include_str!("ui.html");
const MANIFEST_JSON: &str = r##"{
  "name": "Grocery",
  "short_name": "Grocery",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#f6f5f1",
  "theme_color": "#161614",
  "icons": [
    { "src": "/icon.svg", "sizes": "any", "type": "image/svg+xml", "purpose": "any maskable" }
  ]
}"##;
const SW_JS: &str = r#"self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', e => {
  if (e.request.method !== 'GET' || e.request.url.includes('/api/')) return;
  e.respondWith(fetch(e.request).catch(() => caches.match(e.request)));
});
"#;
const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  <rect width="512" height="512" rx="112" fill="#161614"/>
  <g fill="none" stroke="#f6f5f1" stroke-width="28" stroke-linecap="round" stroke-linejoin="round">
    <path d="M124 156h42l32 164h164l28-112H184"/>
    <circle cx="216" cy="376" r="20" fill="#f6f5f1"/>
    <circle cx="348" cy="376" r="20" fill="#f6f5f1"/>
  </g>
</svg>"##;

struct Shared {
    db: Mutex<Db>,
    ai: AiClient,
    public_url: String,
}

impl Shared {
    fn state(&self) -> Result<db::AppState, String> {
        let db = self.db.lock().map_err(|e| e.to_string())?;
        db.state(self.ai.enabled()).map_err(|e| e.to_string())
    }

    fn add_text(&self, text: &str, added_by: &str, sync_ai: bool) -> Result<(Vec<String>, String), String> {
        let (stores, prefs, current_items, max_stops) = {
            let db = self.db.lock().map_err(|e| e.to_string())?;
            (
                db.stores().map_err(|e| e.to_string())?,
                db.preferences().map_err(|e| e.to_string())?,
                db.items().map_err(|e| e.to_string())?,
                db.get_meta("max_stops", "2").parse().unwrap_or(2),
            )
        };

        let parsed = if sync_ai {
            self.ai
                .parse_input(text, &stores, &prefs, &current_items, max_stops)
        } else {
            // Instant <5ms local parse + preference routing; AI refines in background!
            let offline = AiClient {
                gemini_key: None,
                model: self.ai.model.clone(),
            };
            offline.parse_input(text, &stores, &prefs, &current_items, max_stops)
        };

        let mut added_names = Vec::new();
        {
            let db = self.db.lock().map_err(|e| e.to_string())?;
            for p in &parsed.preferences {
                let _ = db.upsert_preference(&p.pattern, &p.preferred_store, &p.note, "manual");
            }
            for it in &parsed.items {
                db.add_item(
                    &it.name,
                    &it.qty,
                    &it.aisle,
                    &it.store_id,
                    it.pinned,
                    &it.reason,
                    added_by,
                )
                .map_err(|e| e.to_string())?;
                added_names.push(it.name.clone());
            }
        }
        Ok((added_names, parsed.reply))
    }

    fn optimize(&self) -> Result<db::AppState, String> {
        let (stores, items, pantry, prefs, max_stops) = {
            let db = self.db.lock().map_err(|e| e.to_string())?;
            (
                db.stores().map_err(|e| e.to_string())?,
                db.items().map_err(|e| e.to_string())?,
                db.pantry().map_err(|e| e.to_string())?,
                db.preferences().map_err(|e| e.to_string())?,
                db.get_meta("max_stops", "2").parse().unwrap_or(2),
            )
        };
        let opt = self
            .ai
            .optimize_and_recipes(&stores, &items, &pantry, &prefs, max_stops);
        let db = self.db.lock().map_err(|e| e.to_string())?;
        for a in &opt.assignments {
            let _ = db.apply_optimization(a.id, &a.store_id, &a.aisle, &a.reason);
        }
        if !opt.strategy.is_empty() {
            let _ = db.set_meta("strategy", &opt.strategy);
        }
        if !opt.recipes.is_empty() {
            let _ = db.replace_recipes(&ai_recipes_to_db(opt.recipes));
        }
        db.state(self.ai.enabled()).map_err(|e| e.to_string())
    }

    fn format_summary(&self) -> Result<String, String> {
        let st = self.state()?;
        let store_names: BTreeMap<String, (String, String)> = st
            .stores
            .iter()
            .map(|s| (s.id.clone(), (s.name.clone(), s.tier.clone())))
            .collect();
        let mut by_store: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for it in st.items.iter().filter(|i| !i.checked) {
            let label = if it.qty.is_empty() {
                it.name.clone()
            } else {
                format!("{} ({})", it.name, it.qty)
            };
            by_store.entry(it.store_id.clone()).or_default().push(label);
        }
        if by_store.is_empty() {
            return Ok(format!("Grocery list is empty.\n{}", self.public_url));
        }
        let mut out = String::new();
        if !st.strategy.is_empty() {
            out.push_str(&st.strategy);
            out.push_str("\n\n");
        }
        for (sid, list) in by_store {
            let (sname, tier) = store_names
                .get(&sid)
                .cloned()
                .unwrap_or((sid.clone(), "near".into()));
            let badge = if tier == "delivery" { " (0 trips)" } else { "" };
            out.push_str(&format!("**{sname}{badge}** ({}): {}\n", list.len(), list.join(", ")));
        }
        out.push_str(&format!("\nOpen list: {}", self.public_url));
        Ok(out)
    }

    fn format_pantry(&self) -> Result<String, String> {
        let st = self.state()?;
        if st.pantry.is_empty() {
            return Ok("On-hand inventory is empty. Snap a fridge/pantry photo or receipt in the web app.".into());
        }
        let now = db::now_ts();
        let mut out = String::from("Estimated on-hand inventory (fuzzy — may be slightly off):\n");
        for p in &st.pantry {
            let exp_note = if p.est_expires_at > 0 {
                let days = (p.est_expires_at - now) / 86_400;
                if days < 0 {
                    format!(" · likely expired ({}d ago)", -days)
                } else if days <= 3 {
                    format!(" · use soon (~{days}d)")
                } else {
                    format!(" · ~{days}d left")
                }
            } else {
                String::new()
            };
            out.push_str(&format!(
                "- [{}] {} {}{} [{}]\n",
                p.location,
                p.name,
                if p.qty.is_empty() { String::new() } else { format!("({})", p.qty) },
                exp_note,
                p.status
            ));
        }
        Ok(out)
    }
}

fn read_body(req: &mut Request) -> Result<String, String> {
    let mut buf = String::new();
    req.as_reader()
        .read_to_string(&mut buf)
        .map_err(|e| format!("read body: {e}"))?;
    Ok(buf)
}

fn json_resp(status: u16, val: &impl serde::Serialize) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(body)
        .with_status_code(StatusCode(status))
        .with_header(
            Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap(),
        )
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
}

fn static_resp(content_type: &str, body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(StatusCode(200))
        .with_header(Header::from_bytes("Content-Type", content_type).unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-cache").unwrap())
}

fn html_resp(html: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    static_resp("text/html; charset=utf-8", html)
}

#[derive(Deserialize)]
struct AddReq {
    text: String,
    #[serde(default)]
    added_by: Option<String>,
    #[serde(default)]
    fast: Option<bool>,
}

#[derive(Deserialize)]
struct DirectAddReq {
    name: String,
    #[serde(default)]
    qty: String,
    #[serde(default)]
    aisle: String,
    #[serde(default)]
    store_id: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
struct PatchItemReq {
    checked: Option<bool>,
    store_id: Option<String>,
    qty: Option<String>,
    aisle: Option<String>,
    #[serde(default)]
    learn: Option<bool>,
}

#[derive(Deserialize)]
struct PantryAddReq {
    name: String,
    #[serde(default)]
    qty: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    shelf_life_days: Option<i64>,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
struct PatchPantryReq {
    status: Option<String>,
    qty: Option<String>,
    extend_days: Option<i64>,
}

#[derive(Deserialize)]
struct ScanPhotoReq {
    image_base64: String,
    #[serde(default = "default_mime")]
    mime_type: String,
    #[serde(default)]
    location: String,
}

fn default_mime() -> String {
    "image/jpeg".to_string()
}

#[derive(Deserialize)]
struct StoreToggleReq {
    enabled: bool,
}

#[derive(Deserialize)]
struct PrefReq {
    pattern: String,
    preferred_store: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
struct SettingsReq {
    max_stops: i64,
}

#[derive(Deserialize)]
struct InboundReq {
    #[serde(default)]
    sender: String,
    body: String,
}

fn handle_mcp(shared: &Arc<Shared>, req_json: &Value) -> Value {
    let id = req_json.get("id").cloned().unwrap_or(Value::Null);
    let method = req_json["method"].as_str().unwrap_or("");
    let params = &req_json["params"];

    let result = match method {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "grocery", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Household grocery list, trip optimizer, online spice/bulk router, and fuzzy fridge/pantry inventory at https://grocery.su.is."
        }),
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": [
                {
                    "name": "grocery_add",
                    "description": "Add one or more grocery items or standing store preferences from natural language (e.g. 'avocados, smoked paprika, 2 lbs chicken thighs, always buy olive oil at costco').",
                    "inputSchema": {
                        "type": "object",
                        "properties": { "text": { "type": "string" } },
                        "required": ["text"]
                    }
                },
                {
                    "name": "grocery_list",
                    "description": "Return the current grocery list grouped by store, trip strategy, and online/delivery picks.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "grocery_pantry",
                    "description": "Return the estimated on-hand fridge/pantry/freezer inventory with likely expiration dates and low-stock flags.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "grocery_optimize",
                    "description": "Re-optimize all unpinned grocery items for fewest trips, best value/quality (including online spice/bulk options), and refresh recipe suggestions using on-hand inventory.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "grocery_prefer",
                    "description": "Save a standing store preference (e.g. pattern='olive oil', store_id='costco').",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "pattern": { "type": "string" },
                            "store_id": { "type": "string" },
                            "note": { "type": "string" }
                        },
                        "required": ["pattern", "store_id"]
                    }
                },
                {
                    "name": "grocery_toggle_store",
                    "description": "Enable or disable a store for the current trip (whole_foods, online, aldi, shoprite, sprouts, target, costco, wegmans).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "store_id": { "type": "string" },
                            "enabled": { "type": "boolean" }
                        },
                        "required": ["store_id", "enabled"]
                    }
                }
            ]
        }),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let a = &params["arguments"];
            let res: Result<String, String> = (|| match name {
                "grocery_add" => {
                    let text = a["text"].as_str().unwrap_or("");
                    if text.trim().is_empty() {
                        Err("text is required".into())
                    } else {
                        let (added, reply) = shared.add_text(text, "mcp", true)?;
                        let summary = shared.format_summary()?;
                        Ok(format!(
                            "{} (added: {})\n\n{}",
                            reply,
                            if added.is_empty() { "none".into() } else { added.join(", ") },
                            summary
                        ))
                    }
                }
                "grocery_list" => shared.format_summary(),
                "grocery_pantry" => shared.format_pantry(),
                "grocery_optimize" => {
                    let _ = shared.optimize()?;
                    shared.format_summary()
                }
                "grocery_prefer" => {
                    let pat = a["pattern"].as_str().unwrap_or("");
                    let sid = a["store_id"].as_str().unwrap_or("");
                    let note = a["note"].as_str().unwrap_or("");
                    let db = shared.db.lock().map_err(|e| e.to_string())?;
                    db.upsert_preference(pat, sid, note, "manual")
                        .map_err(|e| e.to_string())
                        .map(|_| format!("Saved preference: '{pat}' -> {sid}"))
                }
                "grocery_toggle_store" => {
                    let sid = a["store_id"].as_str().unwrap_or("");
                    let en = a["enabled"].as_bool().unwrap_or(true);
                    let db = shared.db.lock().map_err(|e| e.to_string())?;
                    db.set_store_enabled(sid, en)
                        .map_err(|e| e.to_string())
                        .map(|_| format!("Store '{sid}' enabled={en}"))
                }
                other => Err(format!("unknown tool: {other}")),
            })();
            match res {
                Ok(t) => json!({ "content": [{ "type": "text", "text": t }], "isError": false }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            }
        }
        other => {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {other}") }
            });
        }
    };

    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn handle(shared: &Arc<Shared>, mut req: Request) {
    let method = req.method().clone();
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/");

    let resp = match (method, path) {
        (Method::Get, "/") => html_resp(INDEX_HTML),
        (Method::Get, "/manifest.webmanifest") => static_resp("application/manifest+json; charset=utf-8", MANIFEST_JSON),
        (Method::Get, "/sw.js") => static_resp("application/javascript; charset=utf-8", SW_JS),
        (Method::Get, "/icon.svg") => static_resp("image/svg+xml; charset=utf-8", ICON_SVG),
        (Method::Get, "/health") => json_resp(200, &json!({"ok": true})),
        (Method::Get, "/api/state") => match shared.state() {
            Ok(s) => json_resp(200, &s),
            Err(e) => json_resp(500, &json!({"error": e})),
        },
        (Method::Post, "/api/add") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<AddReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let fast = body.fast.unwrap_or(true);
                let who = body.added_by.unwrap_or_else(|| "web".into());
                match shared.add_text(&body.text, &who, !fast) {
                    Ok((added, reply)) => {
                        if fast && shared.ai.enabled() && !added.is_empty() {
                            let bg = Arc::clone(shared);
                            std::thread::spawn(move || {
                                let _ = bg.optimize();
                            });
                        }
                        match shared.state() {
                            Ok(st) => json_resp(200, &json!({"added": added, "reply": reply, "state": st})),
                            Err(e) => json_resp(500, &json!({"error": e})),
                        }
                    }
                    Err(e) => json_resp(400, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/items") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<DirectAddReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let aisle = if body.aisle.trim().is_empty() {
                    ai::guess_aisle(&body.name).to_string()
                } else {
                    body.aisle
                };
                let store_id = if body.store_id.trim().is_empty() {
                    "aldi".to_string()
                } else {
                    body.store_id
                };
                let res = {
                    let db = shared.db.lock().unwrap();
                    db.add_item(&body.name, &body.qty, &aisle, &store_id, body.pinned, &body.reason, "web")
                        .map_err(|e| e.to_string())
                };
                match res.and_then(|_| shared.state()) {
                    Ok(st) => json_resp(200, &st),
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/pantry") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<PantryAddReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let res = {
                    let db = shared.db.lock().unwrap();
                    db.upsert_pantry(
                        &body.name,
                        &body.qty,
                        &body.location,
                        &body.status,
                        "manual",
                        "high",
                        body.shelf_life_days,
                        &body.notes,
                    )
                    .map_err(|e| e.to_string())
                };
                match res.and_then(|_| shared.state()) {
                    Ok(st) => json_resp(200, &st),
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/pantry/scan") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<ScanPhotoReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let loc = if body.location.trim().is_empty() {
                    "Fridge"
                } else {
                    body.location.trim()
                };
                match shared
                    .ai
                    .scan_pantry_photo(&body.mime_type, &body.image_base64, loc)
                {
                    Ok(scan) => {
                        let count = scan.items.len();
                        {
                            let db = shared.db.lock().unwrap();
                            for it in &scan.items {
                                let _ = db.upsert_pantry(
                                    &it.name,
                                    &it.qty,
                                    &it.location,
                                    &it.status,
                                    "fridge_photo",
                                    "high",
                                    if it.shelf_life_days > 0 {
                                        Some(it.shelf_life_days)
                                    } else {
                                        None
                                    },
                                    &it.notes,
                                );
                            }
                        }
                        if count > 0 {
                            let bg = Arc::clone(shared);
                            std::thread::spawn(move || {
                                let _ = bg.optimize();
                            });
                        }
                        match shared.state() {
                            Ok(st) => json_resp(
                                200,
                                &json!({ "detected": count, "summary": scan.summary, "items": scan.items, "state": st }),
                            ),
                            Err(e) => json_resp(500, &json!({"error": e})),
                        }
                    }
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/receipt/scan") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<ScanPhotoReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let stores = shared
                    .db
                    .lock()
                    .unwrap()
                    .stores()
                    .unwrap_or_default();
                match shared
                    .ai
                    .scan_receipt_photo(&body.mime_type, &body.image_base64, &stores)
                {
                    Ok(scan) => {
                        let mut checked_off = 0usize;
                        let count = scan.items.len();
                        {
                            let db = shared.db.lock().unwrap();
                            let store_for_staple = if scan.store_id.is_empty() {
                                "aldi"
                            } else {
                                scan.store_id.as_str()
                            };
                            for it in &scan.items {
                                if db.check_matching_item(&it.name).unwrap_or(false) {
                                    checked_off += 1;
                                }
                                let _ = db.record_staple(&it.name, &it.qty, &it.aisle, store_for_staple);
                                // Non-household items go into fuzzy on-hand inventory with estimated expiration
                                if it.aisle != "Household" {
                                    let note = if it.price.is_empty() {
                                        format!("From {} receipt", scan.store_name)
                                    } else {
                                        format!("{} · {} receipt", it.price, scan.store_name)
                                    };
                                    let _ = db.upsert_pantry(
                                        &it.name,
                                        &it.qty,
                                        &it.location,
                                        "plenty",
                                        "receipt",
                                        "medium",
                                        if it.shelf_life_days > 0 {
                                            Some(it.shelf_life_days)
                                        } else {
                                            None
                                        },
                                        &note,
                                    );
                                }
                            }
                            let _ = db.log_receipt(
                                &scan.store_id,
                                &scan.store_name,
                                &scan.total,
                                count as i64,
                                &scan.summary,
                            );
                        }
                        if count > 0 {
                            let bg = Arc::clone(shared);
                            std::thread::spawn(move || {
                                let _ = bg.optimize();
                            });
                        }
                        match shared.state() {
                            Ok(st) => json_resp(
                                200,
                                &json!({
                                    "items_ingested": count,
                                    "checked_off": checked_off,
                                    "store_name": scan.store_name,
                                    "total": scan.total,
                                    "summary": scan.summary,
                                    "state": st
                                }),
                            ),
                            Err(e) => json_resp(500, &json!({"error": e})),
                        }
                    }
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/optimize") => match shared.optimize() {
            Ok(st) => json_resp(200, &st),
            Err(e) => json_resp(500, &json!({"error": e})),
        },
        (Method::Post, "/api/clear-checked") => {
            let res = {
                let db = shared.db.lock().unwrap();
                db.clear_checked().map_err(|e| e.to_string())
            };
            match res.and_then(|n| Ok((n, shared.state()?))) {
                Ok((n, st)) => json_resp(200, &json!({"cleared": n, "state": st})),
                Err(e) => json_resp(500, &json!({"error": e})),
            }
        }
        (Method::Post, "/api/preferences") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<PrefReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let res = {
                    let db = shared.db.lock().unwrap();
                    db.upsert_preference(&body.pattern, &body.preferred_store, &body.note, "manual")
                        .map_err(|e| e.to_string())
                };
                match res.and_then(|_| shared.state()) {
                    Ok(st) => json_resp(200, &st),
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/settings") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<SettingsReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let stops = body.max_stops.clamp(1, 5);
                {
                    let db = shared.db.lock().unwrap();
                    let _ = db.set_meta("max_stops", &stops.to_string());
                }
                match shared.state() {
                    Ok(st) => json_resp(200, &st),
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/api/inbound") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<InboundReq>(&b).map_err(|e| e.to_string()))
        {
            Ok(body) => {
                let trimmed = body.body.trim();
                let low = trimmed.to_lowercase();
                let reply = if low == "list" || low == "status" {
                    shared.format_summary()
                } else if low == "pantry" || low == "fridge" || low == "inventory" {
                    shared.format_pantry()
                } else if low == "optimize" || low == "plan" || low == "recipes" {
                    shared.optimize().and_then(|_| shared.format_summary())
                } else {
                    let who = if body.sender.is_empty() { "matrix" } else { &body.sender };
                    match shared.add_text(trimmed, who, true) {
                        Ok((added, _)) => {
                            let _ = shared.optimize();
                            shared.format_summary().map(|sum| {
                                if added.is_empty() {
                                    sum
                                } else {
                                    format!("Added **{}**.\n\n{}", added.join(", "), sum)
                                }
                            })
                        }
                        Err(e) => Err(e),
                    }
                };
                match reply {
                    Ok(msg) => json_resp(200, &json!({"reply": msg})),
                    Err(e) => json_resp(500, &json!({"error": e})),
                }
            }
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Post, "/mcp") => match read_body(&mut req)
            .and_then(|b| serde_json::from_str::<Value>(&b).map_err(|e| e.to_string()))
        {
            Ok(v) => json_resp(200, &handle_mcp(shared, &v)),
            Err(e) => json_resp(400, &json!({"error": e})),
        },
        (Method::Patch, p) if p.starts_with("/api/items/") => {
            let id: Result<i64, _> = p.trim_start_matches("/api/items/").parse();
            match (
                id,
                read_body(&mut req)
                    .and_then(|b| serde_json::from_str::<PatchItemReq>(&b).map_err(|e| e.to_string())),
            ) {
                (Ok(id), Ok(body)) => {
                    let res = {
                        let db = shared.db.lock().unwrap();
                        db.update_item(
                            id,
                            body.checked,
                            body.store_id.as_deref(),
                            body.qty.as_deref(),
                            body.aisle.as_deref(),
                            body.learn.unwrap_or(true),
                        )
                        .map_err(|e| e.to_string())
                    };
                    match res.and_then(|_| shared.state()) {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                _ => json_resp(400, &json!({"error": "invalid item update"})),
            }
        }
        (Method::Delete, p) if p.starts_with("/api/items/") => {
            let id: Result<i64, _> = p.trim_start_matches("/api/items/").parse();
            match id {
                Ok(id) => {
                    {
                        let db = shared.db.lock().unwrap();
                        let _ = db.delete_item(id);
                    }
                    match shared.state() {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                Err(_) => json_resp(400, &json!({"error": "invalid id"})),
            }
        }
        (Method::Patch, p) if p.starts_with("/api/pantry/") => {
            let id: Result<i64, _> = p.trim_start_matches("/api/pantry/").parse();
            match (
                id,
                read_body(&mut req)
                    .and_then(|b| serde_json::from_str::<PatchPantryReq>(&b).map_err(|e| e.to_string())),
            ) {
                (Ok(id), Ok(body)) => {
                    let res = {
                        let db = shared.db.lock().unwrap();
                        db.update_pantry(id, body.status.as_deref(), body.qty.as_deref(), body.extend_days)
                            .map_err(|e| e.to_string())
                    };
                    match res.and_then(|_| shared.state()) {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                _ => json_resp(400, &json!({"error": "invalid pantry update"})),
            }
        }
        (Method::Delete, p) if p.starts_with("/api/pantry/") => {
            let id: Result<i64, _> = p.trim_start_matches("/api/pantry/").parse();
            match id {
                Ok(id) => {
                    {
                        let db = shared.db.lock().unwrap();
                        let _ = db.delete_pantry(id);
                    }
                    match shared.state() {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                Err(_) => json_resp(400, &json!({"error": "invalid id"})),
            }
        }
        (Method::Patch, p) if p.starts_with("/api/stores/") => {
            let sid = p.trim_start_matches("/api/stores/");
            match read_body(&mut req)
                .and_then(|b| serde_json::from_str::<StoreToggleReq>(&b).map_err(|e| e.to_string()))
            {
                Ok(body) => {
                    {
                        let db = shared.db.lock().unwrap();
                        let _ = db.set_store_enabled(sid, body.enabled);
                    }
                    match shared.state() {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                Err(e) => json_resp(400, &json!({"error": e})),
            }
        }
        (Method::Delete, p) if p.starts_with("/api/preferences/") => {
            let id: Result<i64, _> = p.trim_start_matches("/api/preferences/").parse();
            match id {
                Ok(id) => {
                    {
                        let db = shared.db.lock().unwrap();
                        let _ = db.delete_preference(id);
                    }
                    match shared.state() {
                        Ok(st) => json_resp(200, &st),
                        Err(e) => json_resp(500, &json!({"error": e})),
                    }
                }
                Err(_) => json_resp(400, &json!({"error": "invalid id"})),
            }
        }
        _ => json_resp(404, &json!({"error": "not found"})),
    };

    let _ = req.respond(resp);
}

fn main() {
    let bind = std::env::var("GROCERY_BIND").unwrap_or_else(|_| "127.0.0.1:8975".into());
    let db_path = PathBuf::from(
        std::env::var("GROCERY_DB").unwrap_or_else(|_| "/var/lib/grocery/grocery.db".into()),
    );
    let public_url = std::env::var("GROCERY_PUBLIC_URL")
        .unwrap_or_else(|_| "https://grocery.su.is".into());

    let db = Db::open(&db_path).unwrap_or_else(|e| panic!("open {}: {e}", db_path.display()));
    let ai = AiClient::from_env();
    eprintln!(
        "grocery listening on http://{bind} (db={}, ai={})",
        db_path.display(),
        if ai.enabled() { &ai.model } else { "offline-heuristic" }
    );

    let shared = Arc::new(Shared {
        db: Mutex::new(db),
        ai,
        public_url,
    });

    let server = Server::http(&bind).unwrap_or_else(|e| panic!("bind {bind}: {e}"));
    for req in server.incoming_requests() {
        let s = Arc::clone(&shared);
        std::thread::spawn(move || handle(&s, req));
    }
}
