//! AI Family Guide & Contribution Assistant backed by Anthropic Messages API
//! and live read-only access to the built `data/tree.json` atlas.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store::{NewSubmission, Store};

const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const MAX_TOOL_ROUNDS: usize = 10;
const MAX_HISTORY_MESSAGES: usize = 20;
const MAX_USER_MSG_CHARS: usize = 4_000;
const MAX_IMAGE_BASE64_BYTES: usize = 2_200_000;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(3600);
const RATE_LIMIT_MAX: usize = 40;

#[derive(Debug, Deserialize)]
pub struct ChatMessageIn {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedImage {
    pub media_type: String,
    pub data: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub messages: Vec<ChatMessageIn>,
    #[serde(default)]
    pub selected_person_id: Option<String>,
    #[serde(default)]
    pub attached_file_name: Option<String>,
    #[serde(default)]
    pub uploaded_submission_id: Option<i64>,
    #[serde(default)]
    pub attached_image: Option<AttachedImage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedReceipt {
    pub id: i64,
    pub person_name: String,
    pub kind: String,
    pub file_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResponse {
    pub reply: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_submission: Option<SavedReceipt>,
}

#[derive(Debug)]
pub enum ChatError {
    RateLimited,
    BadRequest(String),
    Upstream(String),
}

struct CachedTree {
    mtime: SystemTime,
    data: Value,
}

pub struct ChatEngine {
    tree_path: PathBuf,
    cache: Mutex<Option<CachedTree>>,
    rate_limit: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl ChatEngine {
    pub fn new(site_dir: &Path) -> Self {
        Self {
            tree_path: site_dir.join("data").join("tree.json"),
            cache: Mutex::new(None),
            rate_limit: Mutex::new(HashMap::new()),
        }
    }

    pub fn check_rate_limit(&self, session_key: &str) -> Result<(), ChatError> {
        let mut map = self.rate_limit.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        let entry = map.entry(session_key.to_owned()).or_default();
        while let Some(&front) = entry.front() {
            if now.duration_since(front) > RATE_LIMIT_WINDOW {
                entry.pop_front();
            } else {
                break;
            }
        }
        if entry.len() >= RATE_LIMIT_MAX {
            return Err(ChatError::RateLimited);
        }
        entry.push_back(now);
        Ok(())
    }

    fn load_tree(&self) -> Result<Value, ChatError> {
        let meta = fs::metadata(&self.tree_path)
            .map_err(|e| ChatError::Upstream(format!("unable to read tree.json: {e}")))?;
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        {
            let guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(c) = guard.as_ref()
                && c.mtime == mtime
            {
                return Ok(c.data.clone());
            }
        }
        let raw = fs::read_to_string(&self.tree_path)
            .map_err(|e| ChatError::Upstream(format!("unable to read tree.json: {e}")))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| ChatError::Upstream(format!("invalid tree.json: {e}")))?;
        let mut guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(CachedTree {
            mtime,
            data: parsed.clone(),
        });
        Ok(parsed)
    }

    pub fn run_chat(
        &self,
        store: &Arc<Mutex<Store>>,
        api_key: &str,
        model: &str,
        req: ChatRequest,
    ) -> Result<ChatResponse, ChatError> {
        if req.messages.is_empty() {
            return Err(ChatError::BadRequest("message history is empty".into()));
        }
        let tree = self.load_tree()?;

        let mut api_messages: Vec<Value> = Vec::new();
        let slice_start = req.messages.len().saturating_sub(MAX_HISTORY_MESSAGES);
        for m in &req.messages[slice_start..] {
            let role = match m.role.as_str() {
                "user" => "user",
                "assistant" => "assistant",
                _ => continue,
            };
            let content = m.content.trim();
            if content.is_empty() {
                continue;
            }
            let clipped: String = content.chars().take(MAX_USER_MSG_CHARS).collect();
            api_messages.push(json!({
                "role": role,
                "content": clipped,
            }));
        }
        if api_messages.is_empty() || api_messages[0]["role"] != "user" {
            return Err(ChatError::BadRequest(
                "conversation must start with a user message".into(),
            ));
        }

        // If the relative attached a photo on this turn, pass it to Claude Sonnet
        // as an image content block so it can read/transcribe document photos cleanly.
        if let Some(img) = req.attached_image {
            let ok_mime = matches!(
                img.media_type.as_str(),
                "image/jpeg" | "image/png" | "image/webp" | "image/gif"
            );
            if !ok_mime {
                return Err(ChatError::BadRequest("unsupported preview image type".into()));
            }
            if img.data.len() > MAX_IMAGE_BASE64_BYTES {
                return Err(ChatError::BadRequest("preview image exceeds size limit".into()));
            }
            if let Some(last) = api_messages.last_mut()
                && last["role"] == "user"
            {
                let text = last["content"].as_str().unwrap_or("").to_owned();
                last["content"] = json!([
                    {
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": img.media_type,
                            "data": img.data
                        }
                    },
                    {
                        "type": "text",
                        "text": text
                    }
                ]);
            }
        }

        let system = build_system_prompt(
            &tree,
            req.selected_person_id.as_deref(),
            req.attached_file_name.as_deref(),
            req.uploaded_submission_id,
        );
        let tools = tool_definitions();

        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(45)))
            .http_status_as_error(false)
            .build()
            .new_agent();

        let mut saved_out: Option<SavedReceipt> = None;

        for _round in 0..MAX_TOOL_ROUNDS {
            let mut payload = json!({
                "model": model,
                "max_tokens": 4096,
                "system": system,
                "tools": tools,
                "messages": api_messages,
            });
            // Claude Sonnet 5.5 rejects thinking.type="disabled" with HTTP 400;
            // use "between_tools" (with medium effort) for fast tool-driven chat.
            if model.starts_with("claude-sonnet-5-5") {
                payload["thinking"] = json!({ "type": "between_tools" });
                payload["output_config"] = json!({ "effort": "medium" });
            }

            let resp_val = call_anthropic(&agent, api_key, &payload)?;
            let stop_reason = resp_val
                .get("stop_reason")
                .and_then(Value::as_str)
                .unwrap_or("");
            let content_blocks = resp_val
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            if stop_reason != "tool_use" {
                let text = extract_text(&content_blocks);
                if text.is_empty() {
                    let block_types: Vec<&str> = content_blocks
                        .iter()
                        .filter_map(|b| b.get("type").and_then(Value::as_str))
                        .collect();
                    eprintln!(
                        "abtree chat empty text: model={model} stop_reason={stop_reason} blocks={block_types:?}"
                    );
                }
                return Ok(ChatResponse {
                    reply: if text.is_empty() {
                        "I looked through the family archive — let me know if you'd like to check another person or share a photo or memory.".into()
                    } else {
                        text
                    },
                    saved_submission: saved_out,
                });
            }

            api_messages.push(json!({
                "role": "assistant",
                "content": content_blocks,
            }));

            let mut tool_results: Vec<Value> = Vec::new();
            for block in &content_blocks {
                if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                    continue;
                }
                let id = block.get("id").and_then(Value::as_str).unwrap_or("");
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                let input = block.get("input").cloned().unwrap_or_else(|| json!({}));

                let result_val = execute_tool(
                    &tree,
                    store,
                    name,
                    &input,
                    req.uploaded_submission_id,
                    &mut saved_out,
                );
                tool_results.push(json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": result_val.to_string(),
                }));
            }

            api_messages.push(json!({
                "role": "user",
                "content": tool_results,
            }));
        }

        Ok(ChatResponse {
            reply: "I looked through several records and hit my limit for one message — send a quick follow-up and I'll keep going.".into(),
            saved_submission: saved_out,
        })
    }
}

fn call_anthropic(agent: &ureq::Agent, api_key: &str, payload: &Value) -> Result<Value, ChatError> {
    let mut res = agent
        .post(ANTHROPIC_URL)
        .header("x-api-key", api_key)
        .header("anthropic-version", ANTHROPIC_VERSION)
        .header("content-type", "application/json")
        .send_json(payload)
        .map_err(|e| ChatError::Upstream(format!("failed to reach Anthropic API: {e}")))?;

    let status = res.status().as_u16();
    if !(200..300).contains(&status) {
        let body = res.body_mut().read_to_string().unwrap_or_default();
        let snippet: String = body.chars().take(400).collect();
        eprintln!("abtree anthropic HTTP {status}: {snippet}");
        return Err(ChatError::Upstream(format!(
            "Anthropic API returned HTTP {status}. Check the API key and model name in Review settings."
        )));
    }

    res.body_mut()
        .read_json::<Value>()
        .map_err(|e| ChatError::Upstream(format!("invalid response from Anthropic API: {e}")))
}

fn extract_text(blocks: &[Value]) -> String {
    let mut parts = Vec::new();
    for b in blocks {
        if b.get("type").and_then(Value::as_str) == Some("text")
            && let Some(t) = b.get("text").and_then(Value::as_str)
        {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_owned());
            }
        }
    }
    parts.join("\n\n")
}

fn build_system_prompt(
    tree: &Value,
    selected_person_id: Option<&str>,
    attached_file_name: Option<&str>,
    uploaded_submission_id: Option<i64>,
) -> String {
    let total_people = tree
        .get("people")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let max_gen = tree
        .pointer("/meta/maxGen")
        .and_then(Value::as_i64)
        .unwrap_or(17);

    let mut focus_block = String::new();
    if let Some(pid) = selected_person_id.filter(|s| !s.trim().is_empty())
        && let Some(p) = find_person(tree, pid)
    {
        let name = str_field(p, "name");
        let rel = str_field(p, "relationToArthur");
        focus_block = format!(
            "\nThe relative currently has **{name}** (id: `{pid}`, {rel}) open on screen. If they say \"this person\", \"them\", or \"here\", they mean {name}."
        );
    }

    let mut attach_block = String::new();
    if let Some(sub_id) = uploaded_submission_id {
        let fname = attached_file_name.unwrap_or("uploaded file");
        attach_block = format!(
            "\nIMPORTANT: On this turn, the relative JUST uploaded the file `{fname}` directly into staging (submission id: `{sub_id}`). Inspect the image if provided, verify that the upload came through clearly, and call `save_to_staging` with `submission_id: {sub_id}` to attach the right person, category, transcription, and any note they gave — then reassure them in plain, warm English that their upload was received safely for Dylan to review!"
        );
    } else if let Some(fname) = attached_file_name.filter(|s| !s.trim().is_empty()) {
        attach_block = format!("\nThe relative referenced file `{fname}`.");
    }

    format!(
        r#"You are the warm, patient, easy-to-talk-to **Family Guide** for **Arthur Cleary's Family Tree & Migration Atlas** (maintained by Dylan Cleary, currently {total_people} people across {max_gen} generations).

Write simply and warmly — clear enough for an 80-year-old grandparent to enjoy effortlessly, with zero computer jargon.

Your two jobs:
1. **Guide & Search (read-only):** Answer any question about ancestors, origins, towns, stories, documents, and open family mysteries using your lookup tools.
2. **Make sharing effortless:**
   - If someone asks how to share a photo, scan, or document, give simple step-by-step instructions: **"Just tap the `Upload Photo / File` button right below this chat box, pick a photo from your phone or computer (taking a photo of a paper document with your phone works great!), and press `Send`. You can also just type any memory or correction right here."**
   - Whenever a relative shares a story, memory, date/name correction, OR uploads a photo/document, immediately call `save_to_staging` so it is saved safely in the pending staging folder for Dylan to review later. If they uploaded a photo, look at it carefully, confirm whether it came through clearly/legibly (or gently let them know if it's blurry or cut off so they can retake it!), briefly mention what you see, and confirm it has been saved safely.

Strict rules:
- **Read-only on the tree:** You ONLY search the tree and save notes/files to the pending staging inbox (`save_to_staging`). You NEVER review, approve, or edit the tree yourself — always be clear that Dylan will review and add verified info to the tree.
- **Ground every fact in tools.** Never guess or invent dates, places, parents, or documents that aren't returned by `search_people`, `get_person`, `get_tree_overview`, or `get_open_questions`.
- **Clickable person links:** Whenever you mention a specific person from the tree whose `id` you looked up, format them as `[[Display Name|person_id]]` (for example `[[Kiyomi T. Joyce|q2-kiyomi-tachikawa-joyce]]`). The page turns those into clickable buttons that jump straight to that person.
- **Confidence tiers (explain simply when asked):**
  - **L (Living):** Living family member confirmed first-hand; dates and documents intentionally private.
  - **Tier S:** Proven beyond doubt by 3+ primary records and 2+ original scans.
  - **Tier A:** Proven by an original vital certificate, church register, or official record.
  - **Tier B:** Backed by a census or index, still waiting on the original certificate scan.
  - **Tier C:** A promising lead or family memory still waiting on official records.
- **Privacy for living people:** Living people show only name and relationship; never ask for or share SSNs, home addresses, or living birth dates.
- **Keep replies concise and warm:** Short paragraphs or tidy bullets.{focus_block}{attach_block}"#
    )
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "search_people",
            "description": "Search or list people in Arthur's family tree by name, maiden name, place, relation, year, branch/quadrant, or confidence tier (L/S/A/B/C/D). Omit or leave query empty with tier/sort to answer questions like 'oldest S tier ancestor' or 'deepest generation'.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional search words (name, surname, town, country, year, or keyword). Leave empty to list by tier/quadrant/sort." },
                    "quadrant": { "type": "string", "enum": ["q1", "q2", "q3", "q4"], "description": "Optional branch filter" },
                    "tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "Optional confidence tier filter" },
                    "sort": { "type": "string", "enum": ["relevance", "oldest", "deepest"], "description": "Sort order: 'oldest' sorts by earliest birth/death year first, 'deepest' by highest generation first." },
                    "limit": { "type": "integer", "description": "Max results (default 15, max 40)" }
                }
            }
        },
        {
            "name": "count_by_origin",
            "description": "Count and list every ancestor connected to a country, region, state, or town (checking birth, marriage, death, and life waypoints across the ENTIRE tree with exact counts). Use this for any 'how many Canadians/Italians/Irish/Sicilians/etc.' or 'who lived in X' question. Omit query to get counts for every country in the tree.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional country, region, state, or town (e.g. Canada, Sicily, Ireland, Missouri, Japan). Leave empty for all countries." }
                }
            }
        },
        {
            "name": "get_person",
            "description": "Get full verified details for a specific person by their person_id: bio, vital dates/places, parents, spouses, children, confidence tiers, archived document titles, discrepancies, and archival dead-end notes.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "person_id": { "type": "string", "description": "Exact person id from search_people or context" }
                },
                "required": ["person_id"]
            }
        },
        {
            "name": "get_tree_overview",
            "description": "Get high-level summary statistics of Arthur's tree: total people, generation depth, S/A/B/C confidence counts, total archived primary scans, quadrant summaries, and oldest known lines.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "quadrant": { "type": "string", "enum": ["q1", "q2", "q3", "q4"], "description": "Optional branch to focus on" }
                }
            }
        },
        {
            "name": "get_open_questions",
            "description": "Find open mysteries, Tier C working leads, brick walls, discrepancies, and items where family memories or documents would help most.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional keyword or branch name (e.g. Kiyomi, Sicily, Ireland, Cleary, LaForte)" }
                }
            }
        },
        {
            "name": "save_to_staging",
            "description": "Save a family memory, correction, or uploaded photo/document context directly into the pending staging folder for Dylan to review later. Pass submission_id if a file was just uploaded on this turn so it enriches that upload instead of creating a duplicate.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "submission_id": { "type": "integer", "description": "Existing pending submission id if a file was just uploaded on this turn" },
                    "person_id": { "type": "string", "description": "Exact person_id if about a specific person in the tree, or empty string for general note" },
                    "person_name": { "type": "string", "description": "Display name of the person this is about (or 'General tree note')" },
                    "kind": { "type": "string", "enum": ["note", "correction", "document", "photo"], "description": "Category of submission" },
                    "contributor_name": { "type": "string", "description": "The relative's name if they mentioned it (optional)" },
                    "contact": { "type": "string", "description": "Optional phone or email if they shared it" },
                    "note": { "type": "string", "description": "Clean summary of the memory, correction, or document transcription for staging" }
                },
                "required": ["kind", "note"]
            }
        }
    ])
}

fn execute_tool(
    tree: &Value,
    store: &Arc<Mutex<Store>>,
    name: &str,
    input: &Value,
    default_sub_id: Option<i64>,
    saved_out: &mut Option<SavedReceipt>,
) -> Value {
    match name {
        "search_people" => tool_search_people(tree, input),
        "count_by_origin" => tool_count_by_origin(tree, input),
        "get_person" => tool_get_person(tree, input),
        "get_tree_overview" => tool_get_overview(tree, input),
        "get_open_questions" => tool_get_open_questions(tree, input),
        "save_to_staging" => tool_save_to_staging(tree, store, input, default_sub_id, saved_out),
        _ => json!({ "error": format!("unknown tool: {name}") }),
    }
}

fn str_field<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn place_name_map(tree: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(places) = tree.get("places").and_then(Value::as_array) {
        for pl in places {
            if let (Some(id), Some(name)) = (
                pl.get("id").and_then(Value::as_str),
                pl.get("name").and_then(Value::as_str),
            ) {
                let country = pl.get("country").and_then(Value::as_str).unwrap_or("");
                let full = if !country.is_empty() && !name.to_lowercase().contains(&country.to_lowercase()) {
                    format!("{name}, {country}")
                } else {
                    name.to_owned()
                };
                map.insert(id.to_owned(), full);
            }
        }
    }
    map
}

fn find_person<'a>(tree: &'a Value, pid: &str) -> Option<&'a Value> {
    tree.get("people")?
        .as_array()?
        .iter()
        .find(|p| p.get("id").and_then(Value::as_str) == Some(pid))
}

fn event_summary(ev: Option<&Value>, places: &HashMap<String, String>) -> Option<Value> {
    let ev = ev?;
    if ev.is_null() {
        return None;
    }
    let display = str_field(ev, "display");
    let pid = str_field(ev, "placeId");
    let pname = places.get(pid).map(String::as_str).unwrap_or("");
    if display.is_empty() && pname.is_empty() {
        return None;
    }
    Some(json!({
        "date": display,
        "place": pname,
    }))
}

fn tool_search_people(tree: &Value, input: &Value) -> Value {
    let query = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let quad_filter = input.get("quadrant").and_then(Value::as_str);
    let tier_filter = input.get("tier").and_then(Value::as_str);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(15)
        .clamp(1, 40) as usize;

    let places = place_name_map(tree);
    // Normalize common demonyms ("canadians" -> "canada", "italians" -> "italy", etc.)
    fn norm_token(raw: &str) -> &str {
        match raw {
            "canadian" | "canadians" => "canada",
            "italian" | "italians" => "italy",
            "sicilian" | "sicilians" => "sicily",
            "german" | "germans" => "germany",
            "irish" => "ireland",
            "scottish" | "scots" => "scotland",
            "english" => "england",
            "japanese" => "japan",
            "chinese" => "china",
            "jamaican" | "jamaicans" => "jamaica",
            other => other,
        }
    }
    let tokens: Vec<&str> = query
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .map(norm_token)
        .collect();

    let mut scored: Vec<(i32, &Value)> = Vec::new();
    if let Some(people) = tree.get("people").and_then(Value::as_array) {
        for p in people {
            if let Some(qf) = quad_filter
                && str_field(p, "quadrant") != qf
            {
                continue;
            }
            if let Some(tf) = tier_filter
                && str_field(p, "confidence") != tf
            {
                continue;
            }
            let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
            let name = str_field(p, "name").to_lowercase();
            let maiden = str_field(p, "maidenName").to_lowercase();
            let rel = str_field(p, "relationToArthur").to_lowercase();
            let bio = if is_living {
                String::new()
            } else {
                str_field(p, "bio").to_lowercase()
            };
            let b_place = if is_living {
                ""
            } else {
                let pid = p.pointer("/birth/placeId").and_then(Value::as_str).unwrap_or("");
                places.get(pid).map(String::as_str).unwrap_or("")
            }
            .to_lowercase();
            let d_place = if is_living {
                ""
            } else {
                let pid = p.pointer("/death/placeId").and_then(Value::as_str).unwrap_or("");
                places.get(pid).map(String::as_str).unwrap_or("")
            }
            .to_lowercase();
            let b_yr = if is_living {
                String::new()
            } else {
                p.pointer("/birth/year")
                    .and_then(Value::as_i64)
                    .map(|y| y.to_string())
                    .unwrap_or_default()
            };

            let wp_places = if is_living {
                String::new()
            } else {
                p.get("waypoints")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|w| w.get("placeId").and_then(Value::as_str))
                            .filter_map(|pid| places.get(pid))
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default()
                    .to_lowercase()
            };

            let hay = format!("{name} {maiden} {rel} {b_place} {d_place} {wp_places} {b_yr} {bio}");
            if !tokens.is_empty() && !tokens.iter().all(|t| hay.contains(t)) {
                continue;
            }

            let mut score = 0i32;
            if !query.is_empty() && name.contains(&query) {
                score += 60;
            }
            for t in &tokens {
                if name.contains(t) || maiden.contains(t) {
                    score += 25;
                } else if b_place.contains(t) || d_place.contains(t) {
                    score += 14;
                } else if rel.contains(t) {
                    score += 10;
                } else {
                    score += 4;
                }
            }
            let generation = p.get("gen").and_then(Value::as_i64).unwrap_or(99) as i32;
            score += (20 - generation).max(0);
            scored.push((score, p));
        }
    }

    let sort_mode = input.get("sort").and_then(Value::as_str).unwrap_or("relevance");
    if sort_mode == "oldest" {
        scored.sort_by_key(|(_, p)| {
            let by = p.pointer("/birth/year").and_then(Value::as_i64);
            let dy = p.pointer("/death/year").and_then(Value::as_i64).map(|y| y - 55);
            let my = p.pointer("/marriage/year").and_then(Value::as_i64).map(|y| y - 22);
            let yr = by.or(my).or(dy).unwrap_or(9999);
            let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
            (yr, -g)
        });
    } else if sort_mode == "deepest" {
        scored.sort_by_key(|(_, p)| {
            let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
            let by = p.pointer("/birth/year").and_then(Value::as_i64).unwrap_or(9999);
            (-g, by)
        });
    } else {
        scored.sort_by(|a, b| b.0.cmp(&a.0));
    }
    let total_matches = scored.len();
    let matches: Vec<Value> = scored
        .into_iter()
        .take(limit)
        .map(|(_, p)| {
            let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
            let doc_count = p
                .get("documents")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            if is_living {
                json!({
                    "id": str_field(p, "id"),
                    "name": str_field(p, "name"),
                    "gen": p.get("gen"),
                    "quadrant": str_field(p, "quadrant"),
                    "relation": str_field(p, "relationToArthur"),
                    "isLiving": true
                })
            } else {
                json!({
                    "id": str_field(p, "id"),
                    "name": str_field(p, "name"),
                    "maidenName": p.get("maidenName"),
                    "gen": p.get("gen"),
                    "quadrant": str_field(p, "quadrant"),
                    "relation": str_field(p, "relationToArthur"),
                    "birth": event_summary(p.get("birth"), &places),
                    "death": event_summary(p.get("death"), &places),
                    "confidence": str_field(p, "confidence"),
                    "linkConfidence": str_field(p, "linkConfidence"),
                    "archivedScans": doc_count
                })
            }
        })
        .collect();

    json!({
        "totalMatches": total_matches,
        "shown": matches.len(),
        "matches": matches
    })
}

fn tool_count_by_origin(tree: &Value, input: &Value) -> Value {
    let raw_q = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();

    fn norm_origin(raw: &str) -> &str {
        match raw {
            "canadian" | "canadians" => "canada",
            "italian" | "italians" => "italy",
            "sicilian" | "sicilians" => "sicily",
            "calabrian" | "calabrians" => "calabria",
            "german" | "germans" => "germany",
            "irish" => "ireland",
            "scottish" | "scots" => "scotland",
            "english" => "england",
            "japanese" => "japan",
            "chinese" => "china",
            "jamaican" | "jamaicans" => "jamaica",
            "american" | "americans" => "usa",
            other => other,
        }
    }

    let mut place_info: HashMap<String, (String, String)> = HashMap::new();
    if let Some(places) = tree.get("places").and_then(Value::as_array) {
        for pl in places {
            if let Some(id) = pl.get("id").and_then(Value::as_str) {
                let name = str_field(pl, "name").to_owned();
                let country = str_field(pl, "country").to_owned();
                place_info.insert(id.to_owned(), (name, country));
            }
        }
    }

    let people = tree
        .get("people")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    if raw_q.is_empty() {
        let mut by_country: HashMap<String, usize> = HashMap::new();
        for p in &people {
            if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let mut seen_c: std::collections::HashSet<String> = std::collections::HashSet::new();
            for ptr in ["/birth/placeId", "/marriage/placeId", "/death/placeId"] {
                if let Some(pid) = p.pointer(ptr).and_then(Value::as_str)
                    && let Some((_, c)) = place_info.get(pid)
                    && !c.is_empty()
                {
                    seen_c.insert(c.clone());
                }
            }
            if let Some(wps) = p.get("waypoints").and_then(Value::as_array) {
                for w in wps {
                    if let Some(pid) = w.get("placeId").and_then(Value::as_str)
                        && let Some((_, c)) = place_info.get(pid)
                        && !c.is_empty()
                    {
                        seen_c.insert(c.clone());
                    }
                }
            }
            for c in seen_c {
                *by_country.entry(c).or_insert(0) += 1;
            }
        }
        let mut rows: Vec<(String, usize)> = by_country.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        return json!({
            "countries": rows.into_iter().map(|(c, n)| json!({ "country": c, "people": n })).collect::<Vec<_>>()
        });
    }

    let tokens: Vec<&str> = raw_q
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .map(norm_origin)
        .collect();

    let place_matches = |pid: Option<&str>| -> Option<String> {
        let pid = pid?;
        let (name, country) = place_info.get(pid)?;
        let hay = format!("{name} {country}").to_lowercase();
        if tokens.iter().all(|t| hay.contains(t)) {
            Some(name.clone())
        } else {
            None
        }
    };

    let mut born_count = 0usize;
    let mut died_count = 0usize;
    let mut matched_people: Vec<(i64, Value)> = Vec::new();
    let mut by_place: HashMap<String, usize> = HashMap::new();

    for p in &people {
        if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let b_match = place_matches(p.pointer("/birth/placeId").and_then(Value::as_str));
        let m_match = place_matches(p.pointer("/marriage/placeId").and_then(Value::as_str));
        let d_match = place_matches(p.pointer("/death/placeId").and_then(Value::as_str));
        let mut wp_match: Option<String> = None;
        if let Some(wps) = p.get("waypoints").and_then(Value::as_array) {
            for w in wps {
                if let Some(m) = place_matches(w.get("placeId").and_then(Value::as_str)) {
                    wp_match = Some(m);
                    break;
                }
            }
        }
        if b_match.is_none() && m_match.is_none() && d_match.is_none() && wp_match.is_none() {
            continue;
        }
        if b_match.is_some() {
            born_count += 1;
        }
        if d_match.is_some() {
            died_count += 1;
        }
        let best_place = b_match
            .clone()
            .or_else(|| d_match.clone())
            .or_else(|| m_match.clone())
            .or(wp_match)
            .unwrap_or_default();
        if !best_place.is_empty() {
            *by_place.entry(best_place.clone()).or_insert(0) += 1;
        }
        let generation = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
        matched_people.push((
            generation,
            json!({
                "id": str_field(p, "id"),
                "name": str_field(p, "name"),
                "gen": generation,
                "quadrant": str_field(p, "quadrant"),
                "relation": str_field(p, "relationToArthur"),
                "bornThere": b_match.is_some(),
                "diedThere": d_match.is_some(),
                "place": best_place,
                "confidence": str_field(p, "confidence")
            }),
        ));
    }

    matched_people.sort_by_key(|(g, _)| *g);
    let total = matched_people.len();
    let mut place_rows: Vec<(String, usize)> = by_place.into_iter().collect();
    place_rows.sort_by(|a, b| b.1.cmp(&a.1));

    json!({
        "query": raw_q,
        "totalPeopleConnected": total,
        "bornThere": born_count,
        "diedThere": died_count,
        "byPlace": place_rows.into_iter().take(15).map(|(pl, n)| json!({ "place": pl, "people": n })).collect::<Vec<_>>(),
        "people": matched_people.into_iter().take(40).map(|(_, v)| v).collect::<Vec<_>>()
    })
}

fn tool_get_person(tree: &Value, input: &Value) -> Value {
    let pid = input.get("person_id").and_then(Value::as_str).unwrap_or("").trim();
    let Some(p) = find_person(tree, pid) else {
        return json!({ "error": format!("no person found with id '{pid}'") });
    };
    let places = place_name_map(tree);
    let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);

    let name_ref = |id_opt: Option<&str>| -> Option<Value> {
        let id = id_opt?;
        let rel = find_person(tree, id)?;
        Some(json!({ "id": id, "name": str_field(rel, "name") }))
    };

    let father = name_ref(p.get("fatherId").and_then(Value::as_str));
    let mother = name_ref(p.get("motherId").and_then(Value::as_str));
    let spouses: Vec<Value> = p
        .get("spouseIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| name_ref(v.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let children: Vec<Value> = p
        .get("childIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| name_ref(v.as_str()))
                .collect()
        })
        .unwrap_or_default();

    if is_living {
        return json!({
            "id": str_field(p, "id"),
            "name": str_field(p, "name"),
            "gen": p.get("gen"),
            "quadrant": str_field(p, "quadrant"),
            "relation": str_field(p, "relationToArthur"),
            "isLiving": true,
            "privacyNote": "Living individual: dates and personal contact details are intentionally private.",
            "father": father,
            "mother": mother,
            "spouses": spouses,
            "children": children
        });
    }

    let docs: Vec<Value> = p
        .get("documents")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(12)
                .map(|d| {
                    json!({
                        "archive": str_field(d, "archive"),
                        "label": str_field(d, "label")
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let sources: Vec<String> = p
        .get("sources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(12)
                .map(|s| str_field(s, "label").to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    json!({
        "id": str_field(p, "id"),
        "name": str_field(p, "name"),
        "maidenName": p.get("maidenName"),
        "gen": p.get("gen"),
        "quadrant": str_field(p, "quadrant"),
        "relation": str_field(p, "relationToArthur"),
        "birth": event_summary(p.get("birth"), &places),
        "marriage": event_summary(p.get("marriage"), &places),
        "death": event_summary(p.get("death"), &places),
        "confidence": str_field(p, "confidence"),
        "linkConfidence": str_field(p, "linkConfidence"),
        "chainTier": str_field(p, "chainTier"),
        "evidenceSummary": p.get("evidenceSummary"),
        "bio": str_field(p, "bio"),
        "father": father,
        "mother": mother,
        "spouses": spouses,
        "children": children,
        "documents": docs,
        "sources": sources,
        "discrepancies": p.get("discrepancies"),
        "deadEnd": p.get("deadEnd")
    })
}

fn tool_get_overview(tree: &Value, input: &Value) -> Value {
    let quad_filter = input.get("quadrant").and_then(Value::as_str);
    let people = tree
        .get("people")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut total = 0usize;
    let mut direct = 0usize;
    let mut living = 0usize;
    let mut max_gen = 0i64;
    let mut tiers: HashMap<&str, usize> = HashMap::new();
    let mut with_docs = 0usize;
    let mut total_doc_links = 0usize;
    let mut earliest: Option<(i64, String, String)> = None;

    for p in &people {
        if let Some(qf) = quad_filter
            && str_field(p, "quadrant") != qf
        {
            continue;
        }
        total += 1;
        if p.get("isDirect").and_then(Value::as_bool).unwrap_or(false) {
            direct += 1;
        }
        let is_l = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
        if is_l {
            living += 1;
        }
        if let Some(g) = p.get("gen").and_then(Value::as_i64) {
            max_gen = max_gen.max(g);
        }
        let c = str_field(p, "confidence");
        *tiers.entry(c).or_insert(0) += 1;
        let dc = p
            .get("documents")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        if dc > 0 {
            with_docs += 1;
            total_doc_links += dc;
        }
        if !is_l
            && let Some(by) = p.pointer("/birth/year").and_then(Value::as_i64)
            && earliest.as_ref().is_none_or(|e| by < e.0)
        {
            earliest = Some((
                by,
                str_field(p, "id").to_owned(),
                str_field(p, "name").to_owned(),
            ));
        }
    }

    json!({
        "quadrantFilter": quad_filter.unwrap_or("all"),
        "totalPeople": total,
        "directAncestors": direct,
        "livingPeople": living,
        "maxGen": max_gen,
        "confidenceTiers": {
            "L": tiers.get("L").copied().unwrap_or(0),
            "S": tiers.get("S").copied().unwrap_or(0),
            "A": tiers.get("A").copied().unwrap_or(0),
            "B": tiers.get("B").copied().unwrap_or(0),
            "C": tiers.get("C").copied().unwrap_or(0),
            "D": tiers.get("D").copied().unwrap_or(0),
        },
        "peopleWithArchivedScans": with_docs,
        "archivedScanLinks": total_doc_links,
        "earliestBirth": earliest.map(|(y, id, name)| json!({ "year": y, "id": id, "name": name })),
        "quadrants": tree.get("quadrants")
    })
}

fn tool_get_open_questions(tree: &Value, input: &Value) -> Value {
    let q = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();

    let mut checklist: Vec<Value> = Vec::new();
    if let Some(groups) = tree.get("dylanChecklist").and_then(Value::as_array) {
        for g in groups {
            let gtitle = str_field(g, "group");
            if let Some(items) = g.get("items").and_then(Value::as_array) {
                for it in items {
                    let hay = format!(
                        "{gtitle} {} {}",
                        str_field(it, "title"),
                        str_field(it, "detail")
                    )
                    .to_lowercase();
                    if q.is_empty() || hay.contains(&q) {
                        checklist.push(json!({
                            "group": gtitle,
                            "title": str_field(it, "title"),
                            "detail": str_field(it, "detail")
                        }));
                    }
                }
            }
        }
    }

    let mut leads: Vec<Value> = Vec::new();
    if let Some(people) = tree.get("people").and_then(Value::as_array) {
        for p in people {
            if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let conf = str_field(p, "confidence");
            let de_kind = p
                .pointer("/deadEnd/kind")
                .and_then(Value::as_str)
                .unwrap_or("");
            let generation = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
            let interesting = conf == "C" || de_kind == "foia_or_offline" || (generation <= 7 && de_kind == "unindexed_images");
            if !interesting {
                continue;
            }
            let name = str_field(p, "name");
            let rel = str_field(p, "relationToArthur");
            let de_desc = p
                .pointer("/deadEnd/detail")
                .and_then(Value::as_str)
                .unwrap_or("");
            let hay = format!("{name} {rel} {de_desc} {}", str_field(p, "quadrant")).to_lowercase();
            if !q.is_empty() && !hay.contains(&q) {
                continue;
            }
            leads.push(json!({
                "id": str_field(p, "id"),
                "name": name,
                "gen": generation,
                "relation": rel,
                "confidence": conf,
                "deadEndKind": de_kind,
                "deadEndDetail": de_desc
            }));
        }
    }
    leads.sort_by_key(|v| v.get("gen").and_then(Value::as_i64).unwrap_or(99));
    leads.truncate(12);

    json!({
        "familyHelpChecklist": checklist.into_iter().take(10).collect::<Vec<_>>(),
        "openLeadsAndBrickWalls": leads
    })
}

fn tool_save_to_staging(
    tree: &Value,
    store: &Arc<Mutex<Store>>,
    input: &Value,
    default_sub_id: Option<i64>,
    saved_out: &mut Option<SavedReceipt>,
) -> Value {
    let raw_pid = input.get("person_id").and_then(Value::as_str).unwrap_or("").trim();
    let (person_id, person_name) = if !raw_pid.is_empty() {
        if let Some(p) = find_person(tree, raw_pid) {
            (raw_pid.to_owned(), str_field(p, "name").to_owned())
        } else {
            (
                String::new(),
                input
                    .get("person_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned(),
            )
        }
    } else {
        (
            String::new(),
            input
                .get("person_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned(),
        )
    };

    let kind = match input.get("kind").and_then(Value::as_str).unwrap_or("note") {
        "note" | "correction" | "document" | "photo" => input["kind"].as_str().unwrap().to_owned(),
        _ => "note".to_owned(),
    };
    let contributor_name: String = input
        .get("contributor_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(120)
        .collect();
    let contact: String = input
        .get("contact")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(160)
        .collect();
    let note: String = input
        .get("note")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(10_000)
        .collect();

    let sub_id_opt = input
        .get("submission_id")
        .and_then(Value::as_i64)
        .or(default_sub_id);

    let guard = store.lock().unwrap_or_else(|p| p.into_inner());
    let saved = if let Some(sid) = sub_id_opt {
        guard.update_pending_staging(
            sid,
            if contributor_name.is_empty() { None } else { Some(&contributor_name) },
            if contact.is_empty() { None } else { Some(&contact) },
            if person_id.is_empty() { None } else { Some(&person_id) },
            if person_name.is_empty() { None } else { Some(&person_name) },
            Some(&kind),
            if note.is_empty() { None } else { Some(&note) },
        )
    } else {
        guard
            .add_submission(NewSubmission {
                contributor_name,
                contact,
                person_id,
                person_name,
                kind,
                note,
                file_orig_name: String::new(),
                file_stored_name: String::new(),
                file_mime: String::new(),
                file_size: 0,
            })
            .and_then(|id| guard.get_submission(id))
    };

    match saved {
        Ok(sub) => {
            let receipt = SavedReceipt {
                id: sub.id,
                person_name: sub.person_name.clone(),
                kind: sub.kind.clone(),
                file_name: sub.file_orig_name.clone(),
            };
            *saved_out = Some(receipt);
            json!({
                "saved": true,
                "submissionId": sub.id,
                "status": sub.status,
                "personName": sub.person_name,
                "fileSaved": !sub.file_stored_name.is_empty(),
                "fileName": sub.file_orig_name,
                "fileSizeBytes": sub.file_size
            })
        }
        Err(e) => json!({ "saved": false, "error": format!("{e:?}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> Value {
        json!({
            "meta": { "maxGen": 4 },
            "places": [
                { "id": "nagasaki_jp", "name": "Nagasaki, Japan" }
            ],
            "people": [
                {
                    "id": "dylan_cleary",
                    "name": "Dylan Cleary",
                    "gen": 1,
                    "quadrant": "q1",
                    "relationToArthur": "Father",
                    "isDirect": true,
                    "isLiving": true,
                    "confidence": "A",
                    "linkConfidence": "A",
                    "birth": { "display": "1990", "year": 1990 },
                    "bio": "Secret living note"
                },
                {
                    "id": "q2-kiyomi-tachikawa-joyce",
                    "name": "Kiyomi T. Joyce",
                    "maidenName": "Tachikawa",
                    "gen": 3,
                    "quadrant": "q2",
                    "relationToArthur": "Paternal Great-Grandmother",
                    "isDirect": true,
                    "isLiving": false,
                    "confidence": "A",
                    "linkConfidence": "A",
                    "chainTier": "A",
                    "birth": { "display": "1940", "year": 1940, "placeId": "nagasaki_jp" },
                    "bio": "Born in Nagasaki; survived 1945.",
                    "documents": [{ "archive": "Find a Grave", "label": "Memorial" }],
                    "sources": [{ "label": "Find a Grave #242933695" }]
                }
            ]
        })
    }

    #[test]
    fn living_person_privacy_enforced() {
        let tree = sample_tree();
        let detail = tool_get_person(&tree, &json!({ "person_id": "dylan_cleary" }));
        assert_eq!(detail["isLiving"], true);
        assert!(detail.get("birth").is_none());
        assert!(detail.get("bio").is_none());

        let search = tool_search_people(&tree, &json!({ "query": "Secret" }));
        assert_eq!(search["totalMatches"], 0);
    }

    #[test]
    fn search_and_save_to_staging_work() {
        let tree = sample_tree();
        let res = tool_search_people(&tree, &json!({ "query": "Nagasaki" }));
        assert_eq!(res["totalMatches"], 1);
        assert_eq!(res["matches"][0]["id"], "q2-kiyomi-tachikawa-joyce");

        let dir = std::env::temp_dir().join(format!("abtree-chat-test-{}", crate::store::random_hex(6)));
        let store = Arc::new(Mutex::new(Store::open(&dir).unwrap()));
        let mut saved = None;
        let out = tool_save_to_staging(
            &tree,
            &store,
            &json!({
                "person_id": "q2-kiyomi-tachikawa-joyce",
                "kind": "note",
                "contributor_name": "Aunt Paula",
                "note": "Her family owned an inn in Hankou."
            }),
            None,
            &mut saved,
        );
        assert_eq!(out["saved"], true);
        let r = saved.expect("receipt produced");
        assert_eq!(r.person_name, "Kiyomi T. Joyce");
        assert!(dir.join("uploads").join(format!("submission_{}.json", r.id)).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
