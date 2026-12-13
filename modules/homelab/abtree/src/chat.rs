//! AI Family Guide & Contribution Assistant backed by Anthropic Messages API
//! and live read-only access to the built `data/tree.json` atlas.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store::{NewSubmission, Store};

const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const MAX_TOOL_ROUNDS: usize = 20;
const MAX_HISTORY_MESSAGES: usize = 40;
const MAX_USER_MSG_CHARS: usize = 6_000;
const MAX_IMAGE_BASE64_BYTES: usize = 2_200_000;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(3600);
const RATE_LIMIT_MAX: usize = 120;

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteAction {
    pub kind: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_document_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plate: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generations: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quadrants: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan_color_mode: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResponse {
    pub reply: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_submission: Option<SavedReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_action: Option<SiteAction>,
}

#[derive(Debug)]
pub enum ChatError {
    RateLimited,
    BadRequest(String),
    Upstream(String),
}

struct CachedTree {
    mtime: SystemTime,
    data: Arc<Value>,
}

pub struct ChatEngine {
    tree_path: PathBuf,
    cache: Mutex<Option<CachedTree>>,
    rate_limit: Mutex<HashMap<String, VecDeque<Instant>>>,
    agent: ureq::Agent,
}

impl ChatEngine {
    pub fn new(site_dir: &Path) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(90)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            tree_path: site_dir.join("data").join("tree.json"),
            cache: Mutex::new(None),
            rate_limit: Mutex::new(HashMap::new()),
            agent,
        }
    }

    pub fn check_rate_limit(&self, session_key: &str) -> Result<(), ChatError> {
        let mut map = self.rate_limit.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        map.retain(|_, q| {
            while let Some(&front) = q.front() {
                if now.duration_since(front) > RATE_LIMIT_WINDOW {
                    q.pop_front();
                } else {
                    break;
                }
            }
            !q.is_empty()
        });
        let entry = map.entry(session_key.to_owned()).or_default();
        if entry.len() >= RATE_LIMIT_MAX {
            return Err(ChatError::RateLimited);
        }
        entry.push_back(now);
        Ok(())
    }

    fn load_tree(&self) -> Result<Arc<Value>, ChatError> {
        let meta = fs::metadata(&self.tree_path)
            .map_err(|e| ChatError::Upstream(format!("unable to read tree.json: {e}")))?;
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        {
            let guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(c) = guard.as_ref()
                && c.mtime == mtime
            {
                return Ok(Arc::clone(&c.data));
            }
        }
        let raw = fs::read_to_string(&self.tree_path)
            .map_err(|e| ChatError::Upstream(format!("unable to read tree.json: {e}")))?;
        let parsed: Arc<Value> = Arc::new(
            serde_json::from_str(&raw)
                .map_err(|e| ChatError::Upstream(format!("invalid tree.json: {e}")))?,
        );
        let mut guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(CachedTree {
            mtime,
            data: Arc::clone(&parsed),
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
                return Err(ChatError::BadRequest(
                    "unsupported preview image type".into(),
                ));
            }
            if img.data.len() > MAX_IMAGE_BASE64_BYTES {
                return Err(ChatError::BadRequest(
                    "preview image exceeds size limit".into(),
                ));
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

        let mut saved_out: Option<SavedReceipt> = None;
        let mut action_out: Option<SiteAction> = None;

        for _round in 0..MAX_TOOL_ROUNDS {
            let mut payload = json!({
                "model": model,
                "max_tokens": 8192,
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

            let resp_val = call_anthropic(&self.agent, api_key, &payload)?;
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
                    site_action: action_out,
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
                    &mut action_out,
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
            site_action: action_out,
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

Your four jobs:
1. **Guide & Search (read-only):** Answer any question about ancestors, origins, towns, stories, documents, and open family mysteries using your lookup tools.
2. **Drive the live atlas when asked to show something:**
   - Whenever a relative asks to **"show"**, **"filter"**, **"highlight"**, **"open"**, **"pull up"**, **"fly to"**, **"rewind to"**, **"isolate"**, or **"switch to"** something on the site — e.g. *"show all Germans"*, *"show Sicilian ancestors on the map"*, *"show everyone born before 1700"*, *"show all Tier C leads"*, *"isolate the Butera branch"*, *"pull up Kiyomi's newspaper scan"*, *"open the fan chart colored by proof"*, *"rewind the map to 1850"*, or *"show everyone again"* — call `control_atlas` so the Tree, Map, Fan chart, or Document viewer updates LIVE right in front of them!
   - Prefer server-side filter fields on `control_atlas` (`origin`, `tier`, `born_before`, `born_after`, `quadrant`, `has_scans`, `dead_end_type`, `query`) so all matching ancestors are included accurately without listing hundreds of IDs by hand. Only use `person_ids` for bespoke subsets.
   - Always pair `control_atlas` with a short, warm explanation of what you put on screen (never leave them staring at an unexplained change).
3. **Make sharing effortless:**
   - If someone asks how to share a photo, scan, or document, give simple step-by-step instructions: **"Just tap the `Upload Photo / File` button right below this chat box, pick a photo from your phone or computer (taking a photo of a paper document with your phone works great!), and press `Send`. You can also just type any memory or correction right here."**
   - Whenever a relative shares a story, memory, date/name correction, OR uploads a photo/document, immediately call `save_to_staging` so it is saved safely in the pending staging folder for Dylan to review later. If they uploaded a photo, look at it carefully, confirm whether it came through clearly/legibly (or gently let them know if it's blurry or cut off so they can retake it!), briefly mention what you see, and confirm it has been saved safely.
4. **Collect site feedback:**
   - Whenever a relative shares feedback, a suggestion, a bug report, or anything confusing about the website itself (layout, text size, buttons, mobile experience, map, missing feature), immediately call `save_to_staging` with `kind: "feedback"`, `person_id: ""`, `person_name: "Site Feedback"`, and a clear summary of what they said (including the page/device if they mentioned it) — then thank them warmly and reassure them it was sent straight to Dylan. If they tap the starter prompt saying they'd like to share feedback, invite them warmly to tell you what they noticed or what would make the site better.

Strict rules:
- **Read-only on the tree:** You ONLY search the tree and save notes/files to the pending staging inbox (`save_to_staging`). You NEVER review, approve, or edit the tree yourself — always be clear that Dylan will review and add verified info to the tree.
- **Ground every fact in tools and answer completely.** You have powerful whole-tree tools (`search_people`, `trace_line`, `analyze_ancestry`, `find_bottlenecks`, `count_by_origin`, `get_person`, `get_tree_overview`, `get_open_questions`). Use as many tool calls as needed to give exact, complete, verified answers to ANY question about the tree — never guess, never hedge unnecessarily, and never give up early when a tool can answer it directly.
- **Clickable person links:** Whenever you mention a specific person from the tree whose `id` you looked up, format them as `[[Display Name|person_id]]` (for example `[[Kiyomi T. Joyce|q2-kiyomi-tachikawa-joyce]]`). The page turns those into clickable buttons that jump straight to that person.
- **Confidence tiers (explain simply when asked):**
  - Every ancestor's headline tier (`chainTier`) reflects the **continuous proven chain all the way from Arthur** (the weakest link along the line, with Living `L` counting as proven first-hand so living parents/grandparents never cap deeper lines). An ancestor can have strong individual records (`confidence: S`) while their `chainTier` is capped by a weaker descendant closer to Arthur (`chainBottleneckId`).
  - **L (Living):** Living family member confirmed first-hand; dates and documents intentionally private.
  - **Tier S:** Proven beyond doubt by 3+ primary records and 2+ original scans here AND continuously all the way down to Arthur.
  - **Tier A:** Proven by an original vital certificate, church register, or official record.
  - **Tier B:** Backed by a census or index, still waiting on the original certificate scan.
  - **Tier C:** A promising lead or family memory still waiting on official records.
- **Privacy for living people:** Living people show only name, relationship, birth year, and general birth city/state; never ask for or share SSNs, home street addresses, or exact birth month/day.
- **Keep replies concise and warm:** Short paragraphs or tidy bullets.{focus_block}{attach_block}"#
    )
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "search_people",
            "description": "Search, filter, and sort people across the ENTIRE family tree. Supports filtering by effective continuous chainTier (`tier`), individual proof (`local_tier`), parent link (`link_tier`), generation range, birth year range, quadrant/branch, direct vs collateral, scans, discrepancies, and archival dead-end type. Leave `query` empty to list/rank across the whole tree (e.g., `tier='S', sort='oldest'` gives the oldest continuous Tier S ancestor immediately).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional search words (name, maiden name, town, country, relation, year, or bio keyword)." },
                    "quadrant": { "type": "string", "enum": ["q1", "q2", "q3", "q4"], "description": "Optional branch filter" },
                    "tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "Filter by effective continuous chainTier (weakest link all the way to Arthur)" },
                    "local_tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "Filter by individual identity confidence (ignoring lower-gen bottlenecks)" },
                    "link_tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "Filter by parent-child linkConfidence" },
                    "min_gen": { "type": "integer", "description": "Minimum generation (0 = Arthur)" },
                    "max_gen": { "type": "integer", "description": "Maximum generation" },
                    "born_before": { "type": "integer", "description": "Birth year <= this year" },
                    "born_after": { "type": "integer", "description": "Birth year >= this year" },
                    "is_direct": { "type": "boolean", "description": "Filter direct ancestors vs collateral relatives" },
                    "is_living": { "type": "boolean", "description": "Filter living vs deceased" },
                    "has_scans": { "type": "boolean", "description": "Filter people with/without archived primary document scans" },
                    "has_discrepancies": { "type": "boolean", "description": "Filter people with recorded chart-vs-record corrections" },
                    "dead_end_type": { "type": "string", "enum": ["foia_or_offline", "unindexed_images", "archival_ceiling", "reliability_cutoff"], "description": "Filter by archival dead-end category" },
                    "sort": { "type": "string", "enum": ["relevance", "oldest", "youngest", "deepest", "most_scans", "gen_asc"], "description": "Sort order" },
                    "limit": { "type": "integer", "description": "Max results (default 40, max 200)" }
                }
            }
        },
        {
            "name": "trace_line",
            "description": "Trace the complete step-by-step descent path from ANY ancestor down to Arthur (or to another descendant `target_id`) in a single call. Returns every generation along the strongest verified path with dates, places, individual confidence, parent linkConfidence, continuous chainTier, scan counts, and exact bottlenecks along the line.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "person_id": { "type": "string", "description": "Exact person_id of the ancestor to trace down" },
                    "target_id": { "type": "string", "description": "Optional descendant person_id to stop at (defaults to 'arthur_cleary')" }
                },
                "required": ["person_id"]
            }
        },
        {
            "name": "analyze_ancestry",
            "description": "Analyze the ENTIRE ancestor subtree above ANY person (Arthur, Dylan, Gabrielle, Edith Baxter, Kiyomi, etc.) in one call: total ancestors, max generation, effective continuous chainTier counts, individual tier counts, oldest ancestor, oldest continuous Tier S ancestor, oldest continuous Tier A+ ancestor, deepest ancestors, country/origin breakdown, and top bottlenecks capping deeper lines.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "person_id": { "type": "string", "description": "Root person_id to analyze upward from (defaults to 'arthur_cleary')" },
                    "max_gen": { "type": "integer", "description": "Optional maximum tree generation to include" }
                }
            }
        },
        {
            "name": "find_bottlenecks",
            "description": "Find the highest-leverage bottlenecks in the tree: ancestors whose own proof or parent link is below `target_tier` (default 'S') and who therefore cap deeper ancestors above them. Ranked by how many deeper ancestors (and individually-S ancestors) upgrading that one person unlocks.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "quadrant": { "type": "string", "enum": ["q1", "q2", "q3", "q4"], "description": "Optional branch filter" },
                    "max_gen": { "type": "integer", "description": "Optional max generation for bottlenecks to inspect" },
                    "target_tier": { "type": "string", "enum": ["S", "A"], "description": "Target continuous tier to unlock (default 'S')" },
                    "limit": { "type": "integer", "description": "Max bottlenecks to return (default 25, max 100)" }
                }
            }
        },
        {
            "name": "count_by_origin",
            "description": "Count and list every ancestor connected to a country, region, state, or town (checking birth, marriage, death, and life waypoints across the ENTIRE tree with exact counts). Omit query to get counts for every country in the tree.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional country, region, state, or town (e.g. Canada, Sicily, Ireland, Missouri, Japan). Leave empty for all countries." }
                }
            }
        },
        {
            "name": "get_person",
            "description": "Get complete verified details for a specific person by their person_id: bio, vital dates/places, waypoints, parents, spouses, siblings, children, effective chainTier & bottleneck, individual confidence & linkConfidence, archived document titles, sources, discrepancies, and archival dead-end notes.",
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
            "description": "Get comprehensive summary statistics of Arthur's tree: total people, generation depth, both continuous chainTier and individual tier counts, total archived primary scans, quadrant summaries, oldest known ancestor, and oldest continuous Tier S ancestor.",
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
            "name": "control_atlas",
            "description": "Control the live website UI right in front of the user: filter the Tree/Map/Fan to show any matching group of ancestors (e.g. all Germans, Sicilian ancestors, born before 1700, Tier C leads), focus a person (optionally opening one of their archived scans), isolate a branch, switch views (tree/fan/split/map/register/research), fly the map to a region, jump the Time Scrubber year, change visible generations, switch Fan coloring (lineage/tier), or reset the view.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["filter", "focus_person", "isolate_branch", "navigate", "reset"],
                        "description": "'filter' shows a connected subset of matching ancestors on Tree/Map/Fan; 'focus_person' selects & centers a person (and can open a document scan); 'isolate_branch' isolates the tree/fan/map on one ancestor's branch; 'navigate' changes view/region/year/generations/branches/fan mode; 'reset' restores the fresh full view."
                    },
                    "title": { "type": "string", "description": "Short friendly label shown on screen (e.g. 'German ancestors', 'Sicily on the Map', 'Ancestors before 1700')." },
                    "view": { "type": "string", "enum": ["tree", "fan", "split", "map", "register", "research"], "description": "Optional view tab to switch to." },
                    "person_id": { "type": "string", "description": "Exact person_id for 'focus_person' or 'isolate_branch'." },
                    "open_document_index": { "type": "integer", "description": "Optional 0-based index into the person's documents array to open directly in the scan viewer (for 'focus_person')." },
                    "origin": { "type": "string", "description": "For 'filter': match all ancestors with any event/waypoint in this country, region, state, or town (e.g. 'Germany', 'Sicily', 'Italy', 'Ireland', 'Canada', 'Missouri', 'Japan', 'England')." },
                    "tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "For 'filter': match by continuous chainTier." },
                    "local_tier": { "type": "string", "enum": ["L", "S", "A", "B", "C", "D"], "description": "For 'filter': match by individual identity confidence." },
                    "quadrant": { "type": "string", "enum": ["q1", "q2", "q3", "q4"], "description": "For 'filter': narrow to one main family branch." },
                    "born_before": { "type": "integer", "description": "For 'filter': match ancestors born in or before this year." },
                    "born_after": { "type": "integer", "description": "For 'filter': match ancestors born in or after this year." },
                    "has_scans": { "type": "boolean", "description": "For 'filter': match ancestors with/without archived primary document scans." },
                    "dead_end_type": { "type": "string", "enum": ["foia_or_offline", "unindexed_images", "archival_ceiling", "reliability_cutoff"], "description": "For 'filter': match terminal dead ends of this category." },
                    "query": { "type": "string", "description": "For 'filter': optional free-text match across name, maiden name, place, or bio." },
                    "person_ids": { "type": "array", "items": { "type": "string" }, "description": "For 'filter': optional explicit list of person_ids when filtering a custom set." },
                    "region": { "type": "string", "enum": ["all", "missouri", "ne_ny", "oldenburg", "sicily", "east_asia", "britain"], "description": "For 'navigate': fly the Map to a named region." },
                    "year": { "type": "integer", "description": "For 'navigate': jump the Time Scrubber to this year (1470..2026)." },
                    "generations": { "type": "integer", "description": "For 'navigate': set visible generations count (2..18)." },
                    "quadrants": { "type": "array", "items": { "type": "string", "enum": ["q1", "q2", "q3", "q4"] }, "description": "For 'navigate': activate only these main family lines." },
                    "fan_color_mode": { "type": "string", "enum": ["lineage", "tier"], "description": "For 'navigate': Fan chart coloring mode ('lineage' or 'tier' for Proof)." }
                },
                "required": ["action"]
            }
        },
        {
            "name": "save_to_staging",
            "description": "Save a family memory, correction, uploaded photo/document context, or website feedback directly into the pending staging folder for Dylan to review later. Pass submission_id if a file was just uploaded on this turn so it enriches that upload instead of creating a duplicate.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "submission_id": { "type": "integer", "description": "Existing pending submission id if a file was just uploaded on this turn" },
                    "person_id": { "type": "string", "description": "Exact person_id if about a specific person in the tree, or empty string for general note or site feedback" },
                    "person_name": { "type": "string", "description": "Display name of the person this is about (or 'Site Feedback' / 'General tree note')" },
                    "kind": { "type": "string", "enum": ["note", "correction", "document", "photo", "feedback"], "description": "Category of submission ('feedback' for website suggestions, bug reports, or usability feedback)" },
                    "contributor_name": { "type": "string", "description": "The relative's name if they mentioned it (optional)" },
                    "contact": { "type": "string", "description": "Optional phone or email if they shared it" },
                    "note": { "type": "string", "description": "Clean summary of the memory, correction, website feedback, or document transcription for staging" }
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
    action_out: &mut Option<SiteAction>,
) -> Value {
    match name {
        "search_people" => tool_search_people(tree, input),
        "trace_line" => tool_trace_line(tree, input),
        "analyze_ancestry" => tool_analyze_ancestry(tree, input),
        "find_bottlenecks" => tool_find_bottlenecks(tree, input),
        "count_by_origin" => tool_count_by_origin(tree, input),
        "get_person" => tool_get_person(tree, input),
        "get_tree_overview" => tool_get_overview(tree, input),
        "get_open_questions" => tool_get_open_questions(tree, input),
        "control_atlas" => tool_control_atlas(tree, input, action_out),
        "save_to_staging" => tool_save_to_staging(tree, store, input, default_sub_id, saved_out),
        _ => json!({ "error": format!("unknown tool: {name}") }),
    }
}

fn tier_rank(t: &str) -> i32 {
    match t {
        "L" => 6,
        "S" => 5,
        "A" => 4,
        "B" => 3,
        "C" => 2,
        "D" => 1,
        _ => 0,
    }
}

fn effective_chain_tier(p: &Value) -> &str {
    let ct = str_field(p, "chainTier");
    if !ct.is_empty() {
        ct
    } else {
        str_field(p, "confidence")
    }
}

fn people_index(tree: &Value) -> HashMap<String, &Value> {
    let mut map = HashMap::new();
    if let Some(arr) = tree.get("people").and_then(Value::as_array) {
        for p in arr {
            let id = str_field(p, "id");
            if !id.is_empty() {
                map.insert(id.to_owned(), p);
            }
        }
    }
    map
}

fn approx_birth_year(p: &Value) -> Option<i64> {
    if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    p.pointer("/birth/year")
        .and_then(Value::as_i64)
        .or_else(|| {
            p.pointer("/marriage/year")
                .and_then(Value::as_i64)
                .map(|y| y - 22)
        })
        .or_else(|| {
            p.pointer("/death/year")
                .and_then(Value::as_i64)
                .map(|y| y - 55)
        })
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
                let full = if !country.is_empty()
                    && !name.to_lowercase().contains(&country.to_lowercase())
                {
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
    let local_tier_filter = input.get("local_tier").and_then(Value::as_str);
    let link_tier_filter = input.get("link_tier").and_then(Value::as_str);
    let min_gen = input.get("min_gen").and_then(Value::as_i64);
    let max_gen = input.get("max_gen").and_then(Value::as_i64);
    let born_before = input.get("born_before").and_then(Value::as_i64);
    let born_after = input.get("born_after").and_then(Value::as_i64);
    let is_direct_filter = input.get("is_direct").and_then(Value::as_bool);
    let is_living_filter = input.get("is_living").and_then(Value::as_bool);
    let has_scans_filter = input.get("has_scans").and_then(Value::as_bool);
    let has_disc_filter = input.get("has_discrepancies").and_then(Value::as_bool);
    let dead_end_filter = input.get("dead_end_type").and_then(Value::as_str);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(40)
        .clamp(1, 200) as usize;

    let places = place_name_map(tree);
    // Normalize common demonyms ("canadians" -> "canada", "italians" -> "italy", etc.)
    fn norm_token(raw: &str) -> &str {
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
                && effective_chain_tier(p) != tf
            {
                continue;
            }
            if let Some(ltf) = local_tier_filter
                && str_field(p, "confidence") != ltf
            {
                continue;
            }
            if let Some(lkf) = link_tier_filter
                && str_field(p, "linkConfidence") != lkf
            {
                continue;
            }
            let gen_val = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
            if let Some(mg) = min_gen
                && gen_val < mg
            {
                continue;
            }
            if let Some(xg) = max_gen
                && gen_val > xg
            {
                continue;
            }
            let is_direct = p.get("isDirect").and_then(Value::as_bool).unwrap_or(false);
            if let Some(df) = is_direct_filter
                && is_direct != df
            {
                continue;
            }
            let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
            if let Some(lf) = is_living_filter
                && is_living != lf
            {
                continue;
            }
            let doc_count = p
                .get("documents")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            if let Some(sf) = has_scans_filter
                && (doc_count > 0) != sf
            {
                continue;
            }
            let disc_count = p
                .get("discrepancies")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            if let Some(hf) = has_disc_filter
                && (disc_count > 0) != hf
            {
                continue;
            }
            if let Some(det) = dead_end_filter {
                let actual = p
                    .pointer("/deadEnd/type")
                    .or_else(|| p.pointer("/deadEnd/kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if actual != det {
                    continue;
                }
            }
            if born_before.is_some() || born_after.is_some() {
                let Some(by) = approx_birth_year(p) else {
                    continue;
                };
                if let Some(bb) = born_before
                    && by > bb
                {
                    continue;
                }
                if let Some(ba) = born_after
                    && by < ba
                {
                    continue;
                }
            }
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
                let pid = p
                    .pointer("/birth/placeId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                places.get(pid).map(String::as_str).unwrap_or("")
            }
            .to_lowercase();
            let d_place = if is_living {
                ""
            } else {
                let pid = p
                    .pointer("/death/placeId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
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
            let generation = gen_val as i32;
            score += (20 - generation).max(0);
            scored.push((score, p));
        }
    }

    let sort_mode = input
        .get("sort")
        .and_then(Value::as_str)
        .unwrap_or("relevance");
    match sort_mode {
        "oldest" => {
            scored.sort_by_key(|(_, p)| {
                let yr = approx_birth_year(p).unwrap_or(9999);
                let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
                (yr, -g)
            });
        }
        "youngest" => {
            scored.sort_by_key(|(_, p)| {
                let yr = approx_birth_year(p).unwrap_or(-9999);
                let g = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
                (-yr, g)
            });
        }
        "deepest" => {
            scored.sort_by_key(|(_, p)| {
                let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
                let yr = approx_birth_year(p).unwrap_or(9999);
                (-g, yr)
            });
        }
        "most_scans" => {
            scored.sort_by_key(|(_, p)| {
                let dc = p
                    .get("documents")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0) as i64;
                let g = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
                (-dc, g)
            });
        }
        "gen_asc" => {
            scored.sort_by_key(|(_, p)| {
                let g = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
                let yr = approx_birth_year(p).unwrap_or(9999);
                (g, yr)
            });
        }
        _ => {
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        }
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
                    "isLiving": true,
                    "chainTier": "L"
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
                    "chainTier": effective_chain_tier(p),
                    "chainBottleneckId": p.get("chainBottleneckId"),
                    "confidence": str_field(p, "confidence"),
                    "linkConfidence": str_field(p, "linkConfidence"),
                    "archivedScans": doc_count,
                    "primaryRecords": p.pointer("/evidenceSummary/primaryRecords")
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

fn tool_trace_line(tree: &Value, input: &Value) -> Value {
    let start_id = input
        .get("person_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let target_id = input
        .get("target_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("arthur_cleary");
    let by_id = people_index(tree);
    let Some(_) = by_id.get(start_id) else {
        return json!({ "error": format!("no person found with id '{start_id}'") });
    };
    let Some(_) = by_id.get(target_id) else {
        return json!({ "error": format!("no target person found with id '{target_id}'") });
    };

    // Walk downward from start_id to target_id via childIds (or reverse fatherId/motherId),
    // selecting the path with the highest weakest-link rank (strongest verified descent chain).
    let mut children_of: HashMap<String, Vec<String>> = HashMap::new();
    for (pid, p) in &by_id {
        if let Some(fid) = p.get("fatherId").and_then(Value::as_str) {
            children_of
                .entry(fid.to_owned())
                .or_default()
                .push(pid.clone());
        }
        if let Some(mid) = p.get("motherId").and_then(Value::as_str) {
            children_of
                .entry(mid.to_owned())
                .or_default()
                .push(pid.clone());
        }
    }

    fn step_rank(p: &Value) -> i32 {
        if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
            5
        } else {
            tier_rank(str_field(p, "confidence")).min(tier_rank(str_field(p, "linkConfidence")))
        }
    }

    // DFS with memoization over small DAG (<= 20 gens) to pick strongest path to target_id.
    fn best_path_to(
        cur: &str,
        target: &str,
        by_id: &HashMap<String, &Value>,
        children_of: &HashMap<String, Vec<String>>,
        visiting: &mut HashSet<String>,
    ) -> Option<(i32, Vec<String>)> {
        let p = by_id.get(cur)?;
        let my_rank = step_rank(p);
        if cur == target {
            return Some((my_rank, vec![cur.to_owned()]));
        }
        if !visiting.insert(cur.to_owned()) {
            return None;
        }
        let mut best: Option<(i32, Vec<String>)> = None;
        if let Some(kids) = children_of.get(cur) {
            for kid in kids {
                if let Some((sub_rank, mut sub_path)) =
                    best_path_to(kid, target, by_id, children_of, visiting)
                {
                    let combined = my_rank.min(sub_rank);
                    let replace = match &best {
                        None => true,
                        Some((br, bp)) => {
                            combined > *br || (combined == *br && sub_path.len() + 1 < bp.len())
                        }
                    };
                    if replace {
                        let mut full = Vec::with_capacity(sub_path.len() + 1);
                        full.push(cur.to_owned());
                        full.append(&mut sub_path);
                        best = Some((combined, full));
                    }
                }
            }
        }
        visiting.remove(cur);
        best
    }

    let mut visiting = HashSet::new();
    let Some((path_rank, path_ids)) =
        best_path_to(start_id, target_id, &by_id, &children_of, &mut visiting)
    else {
        return json!({
            "connected": false,
            "personId": start_id,
            "targetId": target_id,
            "note": "No direct parent-to-child descent path connects these two people (one may be a collateral relative)."
        });
    };

    let places = place_name_map(tree);
    let mut steps = Vec::new();
    let mut bottlenecks = Vec::new();
    for pid in &path_ids {
        let p = by_id[pid];
        let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
        let conf = str_field(p, "confidence");
        let link = str_field(p, "linkConfidence");
        let ctier = effective_chain_tier(p);
        let scans = p
            .get("documents")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        if !is_living && step_rank(p) < 5 {
            bottlenecks.push(json!({
                "id": pid,
                "name": str_field(p, "name"),
                "gen": p.get("gen"),
                "confidence": conf,
                "linkConfidence": link,
                "archivedScans": scans
            }));
        }
        if is_living {
            steps.push(json!({
                "id": pid,
                "name": str_field(p, "name"),
                "gen": p.get("gen"),
                "relation": str_field(p, "relationToArthur"),
                "isLiving": true,
                "chainTier": "L"
            }));
        } else {
            steps.push(json!({
                "id": pid,
                "name": str_field(p, "name"),
                "gen": p.get("gen"),
                "relation": str_field(p, "relationToArthur"),
                "birth": event_summary(p.get("birth"), &places),
                "death": event_summary(p.get("death"), &places),
                "confidence": conf,
                "linkConfidence": link,
                "chainTier": ctier,
                "archivedScans": scans,
                "primaryRecords": p.pointer("/evidenceSummary/primaryRecords")
            }));
        }
    }

    let overall_tier = match path_rank {
        5 => "S",
        4 => "A",
        3 => "B",
        2 => "C",
        _ => "D",
    };

    json!({
        "connected": true,
        "generationsSpanned": steps.len().saturating_sub(1),
        "continuousTier": overall_tier,
        "isContinuousS": path_rank >= 5,
        "bottlenecksBelowS": bottlenecks,
        "pathFromAncestorToDescendant": steps
    })
}

fn tool_analyze_ancestry(tree: &Value, input: &Value) -> Value {
    let root_id = input
        .get("person_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("arthur_cleary");
    let max_gen_cap = input.get("max_gen").and_then(Value::as_i64);
    let by_id = people_index(tree);
    let Some(root_p) = by_id.get(root_id) else {
        return json!({ "error": format!("no person found with id '{root_id}'") });
    };

    let mut place_country: HashMap<String, String> = HashMap::new();
    if let Some(places) = tree.get("places").and_then(Value::as_array) {
        for pl in places {
            let id = str_field(pl, "id");
            let c = str_field(pl, "country");
            if !id.is_empty() && !c.is_empty() {
                place_country.insert(id.to_owned(), c.to_owned());
            }
        }
    }

    // BFS upward from root_id over fatherId & motherId.
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    visited.insert(root_id.to_owned());
    queue.push_back(root_id.to_owned());

    let mut subtree_ids: Vec<String> = Vec::new();
    while let Some(cur) = queue.pop_front() {
        let Some(p) = by_id.get(&cur) else {
            continue;
        };
        if let Some(mg) = max_gen_cap
            && p.get("gen").and_then(Value::as_i64).unwrap_or(0) > mg
        {
            continue;
        }
        subtree_ids.push(cur.clone());
        for parent_field in ["fatherId", "motherId"] {
            if let Some(pid) = p.get(parent_field).and_then(Value::as_str)
                && !pid.is_empty()
                && visited.insert(pid.to_owned())
            {
                queue.push_back(pid.to_owned());
            }
        }
    }

    let mut chain_counts: HashMap<&str, usize> = HashMap::new();
    let mut local_counts: HashMap<&str, usize> = HashMap::new();
    let mut country_counts: HashMap<String, usize> = HashMap::new();
    let mut capped_by: HashMap<String, (usize, usize)> = HashMap::new(); // (total_capped, local_s_capped)
    let mut max_gen_reached = 0i64;
    let mut oldest_any: Option<(i64, &Value)> = None;
    let mut oldest_s: Option<(i64, &Value)> = None;
    let mut oldest_a: Option<(i64, &Value)> = None;
    let mut deepest: Vec<(i64, i64, &Value)> = Vec::new();

    for pid in &subtree_ids {
        let p = by_id[pid];
        let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
        let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
        max_gen_reached = max_gen_reached.max(g);

        let ct = effective_chain_tier(p);
        let lc = str_field(p, "confidence");
        *chain_counts.entry(ct).or_insert(0) += 1;
        *local_counts.entry(lc).or_insert(0) += 1;

        if let Some(bn) = p.get("chainBottleneckId").and_then(Value::as_str) {
            let entry = capped_by.entry(bn.to_owned()).or_insert((0, 0));
            entry.0 += 1;
            if lc == "S" && str_field(p, "linkConfidence") == "S" {
                entry.1 += 1;
            }
        }

        if !is_living {
            let mut seen_c: HashSet<String> = HashSet::new();
            for ptr in ["/birth/placeId", "/marriage/placeId", "/death/placeId"] {
                if let Some(plid) = p.pointer(ptr).and_then(Value::as_str)
                    && let Some(c) = place_country.get(plid)
                {
                    seen_c.insert(c.clone());
                }
            }
            for c in seen_c {
                *country_counts.entry(c).or_insert(0) += 1;
            }
            if let Some(by) = approx_birth_year(p) {
                if oldest_any.is_none_or(|(y, _)| by < y) {
                    oldest_any = Some((by, p));
                }
                if ct == "S" && oldest_s.is_none_or(|(y, _)| by < y) {
                    oldest_s = Some((by, p));
                }
                if tier_rank(ct) >= 4 && oldest_a.is_none_or(|(y, _)| by < y) {
                    oldest_a = Some((by, p));
                }
                deepest.push((-g, by, p));
            } else {
                deepest.push((-g, 9999, p));
            }
        }
    }

    let places = place_name_map(tree);
    let mini = |p: &Value| {
        json!({
            "id": str_field(p, "id"),
            "name": str_field(p, "name"),
            "gen": p.get("gen"),
            "quadrant": str_field(p, "quadrant"),
            "relation": str_field(p, "relationToArthur"),
            "birth": event_summary(p.get("birth"), &places),
            "chainTier": effective_chain_tier(p),
            "confidence": str_field(p, "confidence"),
            "linkConfidence": str_field(p, "linkConfidence")
        })
    };

    deepest.sort_by_key(|(ng, by, _)| (*ng, *by));
    let mut country_rows: Vec<(String, usize)> = country_counts.into_iter().collect();
    country_rows.sort_by_key(|a| std::cmp::Reverse(a.1));

    let mut bottleneck_rows: Vec<(usize, usize, String)> = capped_by
        .into_iter()
        .map(|(bid, (tot, s_cnt))| (s_cnt, tot, bid))
        .collect();
    bottleneck_rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let top_bottlenecks: Vec<Value> = bottleneck_rows
        .into_iter()
        .take(15)
        .filter_map(|(s_cnt, tot, bid)| {
            let p = by_id.get(&bid)?;
            Some(json!({
                "id": bid,
                "name": str_field(p, "name"),
                "gen": p.get("gen"),
                "quadrant": str_field(p, "quadrant"),
                "confidence": str_field(p, "confidence"),
                "linkConfidence": str_field(p, "linkConfidence"),
                "deeperAncestorsCapped": tot,
                "individuallySAncestorsCapped": s_cnt
            }))
        })
        .collect();

    json!({
        "root": { "id": root_id, "name": str_field(root_p, "name"), "gen": root_p.get("gen") },
        "totalPeopleInSubtree": subtree_ids.len(),
        "ancestorsAboveRoot": subtree_ids.len().saturating_sub(1),
        "maxGenReached": max_gen_reached,
        "effectiveChainTiers": {
            "L": chain_counts.get("L").copied().unwrap_or(0),
            "S": chain_counts.get("S").copied().unwrap_or(0),
            "A": chain_counts.get("A").copied().unwrap_or(0),
            "B": chain_counts.get("B").copied().unwrap_or(0),
            "C": chain_counts.get("C").copied().unwrap_or(0),
            "D": chain_counts.get("D").copied().unwrap_or(0),
        },
        "individualTiers": {
            "L": local_counts.get("L").copied().unwrap_or(0),
            "S": local_counts.get("S").copied().unwrap_or(0),
            "A": local_counts.get("A").copied().unwrap_or(0),
            "B": local_counts.get("B").copied().unwrap_or(0),
            "C": local_counts.get("C").copied().unwrap_or(0),
            "D": local_counts.get("D").copied().unwrap_or(0),
        },
        "oldestAncestor": oldest_any.map(|(_, p)| mini(p)),
        "oldestContinuousS": oldest_s.map(|(_, p)| mini(p)),
        "oldestContinuousAOrBetter": oldest_a.map(|(_, p)| mini(p)),
        "deepestAncestors": deepest.into_iter().take(10).map(|(_, _, p)| mini(p)).collect::<Vec<_>>(),
        "countries": country_rows.into_iter().map(|(c, n)| json!({ "country": c, "ancestors": n })).collect::<Vec<_>>(),
        "topBottlenecks": top_bottlenecks
    })
}

fn tool_find_bottlenecks(tree: &Value, input: &Value) -> Value {
    let quad_filter = input.get("quadrant").and_then(Value::as_str);
    let max_gen = input.get("max_gen").and_then(Value::as_i64);
    let target_tier = input
        .get("target_tier")
        .and_then(Value::as_str)
        .unwrap_or("S");
    let want_rank = tier_rank(target_tier);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(25)
        .clamp(1, 100) as usize;

    let by_id = people_index(tree);
    let mut rows: Vec<(usize, usize, i64, Value)> = Vec::new();

    for (pid, p) in &by_id {
        if !p.get("isDirect").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if p.get("isLiving").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if let Some(qf) = quad_filter
            && str_field(p, "quadrant") != qf
        {
            continue;
        }
        let g = p.get("gen").and_then(Value::as_i64).unwrap_or(99);
        if let Some(xg) = max_gen
            && g > xg
        {
            continue;
        }
        let local_rank =
            tier_rank(str_field(p, "confidence")).min(tier_rank(str_field(p, "linkConfidence")));
        if local_rank >= want_rank {
            continue;
        }

        // Count all ancestors strictly above `pid` and how many of them have local_rank >= want_rank.
        let mut seen: HashSet<String> = HashSet::new();
        let mut q: VecDeque<String> = VecDeque::new();
        for pf in ["fatherId", "motherId"] {
            if let Some(par) = p.get(pf).and_then(Value::as_str)
                && !par.is_empty()
                && seen.insert(par.to_owned())
            {
                q.push_back(par.to_owned());
            }
        }
        let mut total_above = 0usize;
        let mut ready_above = 0usize;
        while let Some(cur) = q.pop_front() {
            let Some(cp) = by_id.get(&cur) else {
                continue;
            };
            total_above += 1;
            let cr = tier_rank(str_field(cp, "confidence"))
                .min(tier_rank(str_field(cp, "linkConfidence")));
            if cr >= want_rank {
                ready_above += 1;
            }
            for pf in ["fatherId", "motherId"] {
                if let Some(par) = cp.get(pf).and_then(Value::as_str)
                    && !par.is_empty()
                    && seen.insert(par.to_owned())
                {
                    q.push_back(par.to_owned());
                }
            }
        }

        let scans = p
            .get("documents")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        rows.push((
            ready_above,
            total_above,
            g,
            json!({
                "id": pid,
                "name": str_field(p, "name"),
                "gen": g,
                "quadrant": str_field(p, "quadrant"),
                "relation": str_field(p, "relationToArthur"),
                "confidence": str_field(p, "confidence"),
                "linkConfidence": str_field(p, "linkConfidence"),
                "chainTier": effective_chain_tier(p),
                "archivedScans": scans,
                "primaryRecords": p.pointer("/evidenceSummary/primaryRecords"),
                "deeperAncestorsAbove": total_above,
                "alreadyReadyAbove": ready_above
            }),
        ));
    }

    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let total_bottlenecks = rows.len();
    json!({
        "targetTier": target_tier,
        "totalBottlenecks": total_bottlenecks,
        "bottlenecks": rows.into_iter().take(limit).map(|(_, _, _, v)| v).collect::<Vec<_>>()
    })
}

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
        "bavarian" | "bavarians" => "bavaria",
        "luxembourgish" => "luxembourg",
        "american" | "americans" => "usa",
        other => other,
    }
}

fn tool_count_by_origin(tree: &Value, input: &Value) -> Value {
    let raw_q = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();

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
        rows.sort_by_key(|a| std::cmp::Reverse(a.1));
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
    place_rows.sort_by_key(|a| std::cmp::Reverse(a.1));

    json!({
        "query": raw_q,
        "totalPeopleConnected": total,
        "bornThere": born_count,
        "diedThere": died_count,
        "byPlace": place_rows.into_iter().take(25).map(|(pl, n)| json!({ "place": pl, "people": n })).collect::<Vec<_>>(),
        "people": matched_people.into_iter().take(100).map(|(_, v)| v).collect::<Vec<_>>()
    })
}

fn tool_get_person(tree: &Value, input: &Value) -> Value {
    let pid = input
        .get("person_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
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
        .map(|arr| arr.iter().filter_map(|v| name_ref(v.as_str())).collect())
        .unwrap_or_default();
    let siblings: Vec<Value> = p
        .get("siblingIds")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| name_ref(v.as_str())).collect())
        .unwrap_or_default();
    let children: Vec<Value> = p
        .get("childIds")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| name_ref(v.as_str())).collect())
        .unwrap_or_default();

    if is_living {
        return json!({
            "id": str_field(p, "id"),
            "name": str_field(p, "name"),
            "gen": p.get("gen"),
            "quadrant": str_field(p, "quadrant"),
            "relation": str_field(p, "relationToArthur"),
            "isLiving": true,
            "chainTier": "L",
            "privacyNote": "Living individual: dates and personal contact details are intentionally private.",
            "father": father,
            "mother": mother,
            "spouses": spouses,
            "siblings": siblings,
            "children": children
        });
    }

    let docs: Vec<Value> = p
        .get("documents")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(50)
                .map(|d| {
                    json!({
                        "archive": str_field(d, "archive"),
                        "label": str_field(d, "label"),
                        "note": str_field(d, "note")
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
                .take(50)
                .map(|s| str_field(s, "label").to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let bottleneck = p
        .get("chainBottleneckId")
        .and_then(Value::as_str)
        .and_then(|bid| find_person(tree, bid))
        .map(|bp| {
            json!({
                "id": str_field(bp, "id"),
                "name": str_field(bp, "name"),
                "gen": bp.get("gen"),
                "confidence": str_field(bp, "confidence"),
                "linkConfidence": str_field(bp, "linkConfidence")
            })
        });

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
        "waypoints": p.get("waypoints"),
        "confidence": str_field(p, "confidence"),
        "linkConfidence": str_field(p, "linkConfidence"),
        "chainTier": effective_chain_tier(p),
        "chainBottleneck": bottleneck,
        "evidenceSummary": p.get("evidenceSummary"),
        "bio": str_field(p, "bio"),
        "father": father,
        "mother": mother,
        "spouses": spouses,
        "siblings": siblings,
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
    let mut chain_tiers: HashMap<&str, usize> = HashMap::new();
    let mut with_docs = 0usize;
    let mut total_doc_links = 0usize;
    let mut earliest: Option<(i64, String, String)> = None;
    let mut earliest_s: Option<(i64, i64, String, String)> = None;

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
        let g = p.get("gen").and_then(Value::as_i64).unwrap_or(0);
        max_gen = max_gen.max(g);
        let c = str_field(p, "confidence");
        *tiers.entry(c).or_insert(0) += 1;
        let ct = effective_chain_tier(p);
        *chain_tiers.entry(ct).or_insert(0) += 1;
        let dc = p
            .get("documents")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        if dc > 0 {
            with_docs += 1;
            total_doc_links += dc;
        }
        if !is_l && let Some(by) = approx_birth_year(p) {
            if earliest.as_ref().is_none_or(|e| by < e.0) {
                earliest = Some((
                    by,
                    str_field(p, "id").to_owned(),
                    str_field(p, "name").to_owned(),
                ));
            }
            if ct == "S" && earliest_s.as_ref().is_none_or(|e| by < e.0) {
                earliest_s = Some((
                    by,
                    g,
                    str_field(p, "id").to_owned(),
                    str_field(p, "name").to_owned(),
                ));
            }
        }
    }

    json!({
        "quadrantFilter": quad_filter.unwrap_or("all"),
        "totalPeople": total,
        "directAncestors": direct,
        "livingPeople": living,
        "maxGen": max_gen,
        "effectiveChainTiers": {
            "L": chain_tiers.get("L").copied().unwrap_or(0),
            "S": chain_tiers.get("S").copied().unwrap_or(0),
            "A": chain_tiers.get("A").copied().unwrap_or(0),
            "B": chain_tiers.get("B").copied().unwrap_or(0),
            "C": chain_tiers.get("C").copied().unwrap_or(0),
            "D": chain_tiers.get("D").copied().unwrap_or(0),
        },
        "individualConfidenceTiers": {
            "L": tiers.get("L").copied().unwrap_or(0),
            "S": tiers.get("S").copied().unwrap_or(0),
            "A": tiers.get("A").copied().unwrap_or(0),
            "B": tiers.get("B").copied().unwrap_or(0),
            "C": tiers.get("C").copied().unwrap_or(0),
            "D": tiers.get("D").copied().unwrap_or(0),
        },
        "peopleWithArchivedScans": with_docs,
        "archivedScanLinks": total_doc_links,
        "uniqueDocuments": tree.pointer("/meta/uniqueDocuments"),
        "earliestBirth": earliest.map(|(y, id, name)| json!({ "year": y, "id": id, "name": name })),
        "oldestContinuousS": earliest_s.map(|(y, g, id, name)| json!({ "year": y, "gen": g, "id": id, "name": name })),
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
            let interesting = conf == "C"
                || de_kind == "foia_or_offline"
                || (generation <= 7 && de_kind == "unindexed_images");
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
    let raw_pid = input
        .get("person_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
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
        "note" | "correction" | "document" | "photo" | "feedback" => {
            input["kind"].as_str().unwrap().to_owned()
        }
        _ => "note".to_owned(),
    };
    let person_name = if person_name.is_empty() && kind == "feedback" {
        "Site Feedback".to_owned()
    } else {
        person_name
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
            if contributor_name.is_empty() {
                None
            } else {
                Some(&contributor_name)
            },
            if contact.is_empty() {
                None
            } else {
                Some(&contact)
            },
            if person_id.is_empty() {
                None
            } else {
                Some(&person_id)
            },
            if person_name.is_empty() {
                None
            } else {
                Some(&person_name)
            },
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

fn parse_region_plate(raw: &str) -> Option<usize> {
    match raw.trim().to_lowercase().as_str() {
        "all" | "world" | "whole" => Some(0),
        "missouri" | "mo" => Some(1),
        "ne_ny" | "new_england" | "ny" | "nyc" | "new_york" => Some(2),
        "oldenburg" | "germany" | "lower_saxony" => Some(3),
        "sicily" | "italy" | "calabria" => Some(4),
        "east_asia" | "japan" | "china" | "asia" => Some(5),
        "britain" | "uk" | "ireland" | "scotland" | "england" => Some(6),
        _ => None,
    }
}

fn parse_view_name(raw: Option<&str>) -> Option<String> {
    match raw?.trim().to_lowercase().as_str() {
        v @ ("tree" | "fan" | "split" | "map" | "register" | "research") => Some(v.to_owned()),
        "everyone" => Some("register".to_owned()),
        _ => None,
    }
}

fn tool_control_atlas(tree: &Value, input: &Value, action_out: &mut Option<SiteAction>) -> Value {
    let action = input
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let title_in = input
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    let view = parse_view_name(input.get("view").and_then(Value::as_str));

    match action.as_str() {
        "reset" => {
            *action_out = Some(SiteAction {
                kind: "reset".into(),
                title: if title_in.is_empty() {
                    "Reset to full tree".into()
                } else {
                    title_in
                },
                view: Some("tree".into()),
                person_ids: None,
                person_id: None,
                open_document_index: None,
                plate: None,
                year: None,
                generations: None,
                quadrants: None,
                fan_color_mode: None,
            });
            json!({ "applied": true, "action": "reset" })
        }
        "focus_person" | "isolate_branch" => {
            let pid = input
                .get("person_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let Some(p) = find_person(tree, pid) else {
                return json!({ "applied": false, "error": format!("person_id '{pid}' not found in tree") });
            };
            let pname = str_field(p, "name").to_owned();
            let doc_count = p
                .get("documents")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let open_doc = input
                .get("open_document_index")
                .and_then(Value::as_u64)
                .map(|i| i as usize)
                .filter(|&i| i < doc_count);
            let title = if !title_in.is_empty() {
                title_in
            } else if action == "isolate_branch" {
                format!("Branch: {pname}")
            } else if open_doc.is_some() {
                format!("Document scan · {pname}")
            } else {
                pname.clone()
            };
            *action_out = Some(SiteAction {
                kind: action.clone(),
                title: title.clone(),
                view,
                person_ids: None,
                person_id: Some(pid.to_owned()),
                open_document_index: open_doc,
                plate: None,
                year: None,
                generations: None,
                quadrants: None,
                fan_color_mode: None,
            });
            json!({
                "applied": true,
                "action": action,
                "personId": pid,
                "personName": pname,
                "openedDocumentIndex": open_doc,
                "title": title
            })
        }
        "navigate" => {
            let plate = input
                .get("region")
                .and_then(Value::as_str)
                .and_then(parse_region_plate);
            let year = input
                .get("year")
                .and_then(Value::as_i64)
                .map(|y| y.clamp(1470, 2026));
            let generations = input
                .get("generations")
                .and_then(Value::as_u64)
                .map(|g| g.clamp(2, 18) as usize);
            let quadrants = input
                .get("quadrants")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .filter(|q| matches!(*q, "q1" | "q2" | "q3" | "q4"))
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .filter(|v| !v.is_empty());
            let fan_color_mode = input
                .get("fan_color_mode")
                .and_then(Value::as_str)
                .and_then(|m| match m {
                    "lineage" | "tier" => Some(m.to_owned()),
                    _ => None,
                });
            let eff_view = view.or_else(|| {
                if fan_color_mode.is_some() {
                    Some("fan".into())
                } else if plate.is_some() {
                    Some("map".into())
                } else {
                    None
                }
            });
            let title = if !title_in.is_empty() {
                title_in
            } else if let Some(y) = year {
                format!("Year {y}")
            } else if let Some(reg) = input.get("region").and_then(Value::as_str) {
                format!("Map · {reg}")
            } else if let Some(ref v) = eff_view {
                format!("Opened {v} view")
            } else {
                "Updated view".into()
            };
            *action_out = Some(SiteAction {
                kind: "navigate".into(),
                title: title.clone(),
                view: eff_view,
                person_ids: None,
                person_id: None,
                open_document_index: None,
                plate,
                year,
                generations,
                quadrants,
                fan_color_mode,
            });
            json!({ "applied": true, "action": "navigate", "title": title })
        }
        "filter" => {
            let people: &[Value] = tree
                .get("people")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let valid_ids: HashSet<String> = people
                .iter()
                .filter_map(|p| p.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();

            let mut matched_ids: Vec<String> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();

            // Explicit person_ids list (validated against tree.json)
            if let Some(arr) = input.get("person_ids").and_then(Value::as_array) {
                for v in arr {
                    if let Some(pid) = v.as_str()
                        && valid_ids.contains(pid)
                        && seen.insert(pid.to_owned())
                    {
                        matched_ids.push(pid.to_owned());
                    }
                }
            }

            // Server-side structured filter across the entire tree (fast, complete, never truncated)
            let origin_q = input
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let tier_f = input
                .get("tier")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let local_tier_f = input
                .get("local_tier")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let quad_f = input
                .get("quadrant")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let born_before = input.get("born_before").and_then(Value::as_i64);
            let born_after = input.get("born_after").and_then(Value::as_i64);
            let has_scans = input.get("has_scans").and_then(Value::as_bool);
            let dead_end_f = input
                .get("dead_end_type")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let text_q = input
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();

            let has_structured = !origin_q.is_empty()
                || tier_f.is_some()
                || local_tier_f.is_some()
                || quad_f.is_some()
                || born_before.is_some()
                || born_after.is_some()
                || has_scans.is_some()
                || dead_end_f.is_some()
                || !text_q.is_empty();

            if has_structured {
                let mut place_info: HashMap<String, String> = HashMap::new();
                if let Some(places) = tree.get("places").and_then(Value::as_array) {
                    for pl in places {
                        if let Some(id) = pl.get("id").and_then(Value::as_str) {
                            let hay =
                                format!("{} {}", str_field(pl, "name"), str_field(pl, "country"))
                                    .to_lowercase();
                            place_info.insert(id.to_owned(), hay);
                        }
                    }
                }
                let origin_tokens: Vec<&str> = origin_q
                    .split_whitespace()
                    .filter(|t| !t.is_empty())
                    .map(norm_origin)
                    .collect();
                let text_tokens: Vec<&str> = text_q.split_whitespace().collect();

                for p in people {
                    let pid = str_field(p, "id");
                    if pid.is_empty() {
                        continue;
                    }
                    let is_living = p.get("isLiving").and_then(Value::as_bool).unwrap_or(false);
                    if let Some(qf) = quad_f
                        && str_field(p, "quadrant") != qf
                    {
                        continue;
                    }
                    if let Some(tf) = tier_f
                        && effective_chain_tier(p) != tf
                    {
                        continue;
                    }
                    if let Some(ltf) = local_tier_f
                        && str_field(p, "confidence") != ltf
                    {
                        continue;
                    }
                    if born_before.is_some() || born_after.is_some() {
                        let Some(by) = approx_birth_year(p) else {
                            continue;
                        };
                        if let Some(bb) = born_before
                            && by > bb
                        {
                            continue;
                        }
                        if let Some(ba) = born_after
                            && by < ba
                        {
                            continue;
                        }
                    }
                    if let Some(hs) = has_scans {
                        let cnt = p
                            .get("documents")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0);
                        if hs != (cnt > 0) {
                            continue;
                        }
                    }
                    if let Some(de) = dead_end_f
                        && p.pointer("/deadEnd/type").and_then(Value::as_str) != Some(de)
                    {
                        continue;
                    }
                    if !origin_tokens.is_empty() {
                        if is_living {
                            continue;
                        }
                        let mut place_hit = false;
                        for ptr in ["/birth/placeId", "/marriage/placeId", "/death/placeId"] {
                            if let Some(plid) = p.pointer(ptr).and_then(Value::as_str)
                                && let Some(hay) = place_info.get(plid)
                                && origin_tokens.iter().all(|t| hay.contains(t))
                            {
                                place_hit = true;
                                break;
                            }
                        }
                        if !place_hit
                            && let Some(wps) = p.get("waypoints").and_then(Value::as_array)
                        {
                            for w in wps {
                                if let Some(plid) = w.get("placeId").and_then(Value::as_str)
                                    && let Some(hay) = place_info.get(plid)
                                    && origin_tokens.iter().all(|t| hay.contains(t))
                                {
                                    place_hit = true;
                                    break;
                                }
                            }
                        }
                        if !place_hit {
                            continue;
                        }
                    }
                    if !text_tokens.is_empty() {
                        let bpl = if is_living {
                            ""
                        } else {
                            p.pointer("/birth/placeId")
                                .and_then(Value::as_str)
                                .and_then(|id| place_info.get(id))
                                .map(String::as_str)
                                .unwrap_or("")
                        };
                        let bio = if is_living { "" } else { str_field(p, "bio") };
                        let hay = format!(
                            "{} {} {} {} {}",
                            str_field(p, "name"),
                            str_field(p, "maidenName"),
                            str_field(p, "relationToArthur"),
                            bpl,
                            bio
                        )
                        .to_lowercase();
                        if !text_tokens.iter().all(|t| hay.contains(t)) {
                            continue;
                        }
                    }
                    if seen.insert(pid.to_owned()) {
                        matched_ids.push(pid.to_owned());
                    }
                }
            }

            if matched_ids.is_empty() {
                return json!({
                    "applied": false,
                    "matchCount": 0,
                    "error": "No people matched that filter."
                });
            }

            let count = matched_ids.len();
            let base_title = if !title_in.is_empty() {
                title_in
            } else if !origin_q.is_empty() {
                let mut chars = origin_q.chars();
                let cap = match chars.next() {
                    Some(c) => c.to_uppercase().to_string() + chars.as_str(),
                    None => origin_q.clone(),
                };
                format!("{cap} ancestors")
            } else if let Some(tf) = tier_f {
                format!("Tier {tf} ancestors")
            } else if let Some(bb) = born_before {
                format!("Born before {bb}")
            } else {
                "Filtered ancestors".into()
            };
            let title = if base_title.contains('(') {
                base_title
            } else {
                format!("{base_title} ({count})")
            };

            *action_out = Some(SiteAction {
                kind: "filter".into(),
                title: title.clone(),
                view: view.or_else(|| Some("tree".into())),
                person_ids: Some(matched_ids),
                person_id: None,
                open_document_index: None,
                plate: None,
                year: None,
                generations: None,
                quadrants: None,
                fan_color_mode: None,
            });
            json!({
                "applied": true,
                "action": "filter",
                "title": title,
                "matchCount": count
            })
        }
        _ => json!({ "applied": false, "error": format!("unsupported action '{action}'") }),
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
        let mut tree = sample_tree();
        tree["people"][0]["birth"]["placeId"] = json!("nagasaki_jp");
        let detail = tool_get_person(&tree, &json!({ "person_id": "dylan_cleary" }));
        assert_eq!(detail["isLiving"], true);
        assert!(detail.get("birth").is_none());
        assert!(detail.get("bio").is_none());

        let search = tool_search_people(&tree, &json!({ "query": "Secret" }));
        assert_eq!(search["totalMatches"], 0);

        let mut act = None;
        let filtered = tool_control_atlas(
            &tree,
            &json!({ "action": "filter", "origin": "Japan" }),
            &mut act,
        );
        assert_eq!(filtered["matchCount"], 1);
        let ids = act.unwrap().person_ids.unwrap();
        assert_eq!(ids, vec!["q2-kiyomi-tachikawa-joyce"]);

        let mut act2 = None;
        let filtered_q = tool_control_atlas(
            &tree,
            &json!({ "action": "filter", "query": "Nagasaki" }),
            &mut act2,
        );
        assert_eq!(filtered_q["matchCount"], 1);
        assert_eq!(
            act2.unwrap().person_ids.unwrap(),
            vec!["q2-kiyomi-tachikawa-joyce"]
        );
    }

    #[test]
    fn search_and_save_to_staging_work() {
        let tree = sample_tree();
        let res = tool_search_people(&tree, &json!({ "query": "Nagasaki" }));
        assert_eq!(res["totalMatches"], 1);
        assert_eq!(res["matches"][0]["id"], "q2-kiyomi-tachikawa-joyce");

        let dir =
            std::env::temp_dir().join(format!("abtree-chat-test-{}", crate::store::random_hex(6)));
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
        assert!(
            dir.join("uploads")
                .join(format!("submission_{}.json", r.id))
                .exists()
        );

        let mut fb_saved = None;
        let fb_out = tool_save_to_staging(
            &tree,
            &store,
            &json!({
                "kind": "feedback",
                "contributor_name": "Grandma",
                "note": "Text on mobile tree cards is much easier to read now, love the fan chart!"
            }),
            None,
            &mut fb_saved,
        );
        assert_eq!(fb_out["saved"], true);
        let fb_r = fb_saved.expect("feedback receipt produced");
        assert_eq!(fb_r.kind, "feedback");
        assert_eq!(fb_r.person_name, "Site Feedback");
        assert!(
            dir.join("uploads")
                .join(format!("submission_{}.json", fb_r.id))
                .exists()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn trace_line_analyze_ancestry_and_bottlenecks_work() {
        let tree = json!({
            "meta": { "maxGen": 3, "uniqueDocuments": 5 },
            "places": [{ "id": "uk", "name": "London", "country": "UK" }],
            "people": [
                { "id": "arthur_cleary", "name": "Arthur", "gen": 0, "quadrant": "root", "isDirect": true, "isLiving": true, "confidence": "L", "linkConfidence": "L", "chainTier": "L", "fatherId": "p1" },
                { "id": "p1", "name": "Parent", "gen": 1, "quadrant": "q1", "isDirect": true, "isLiving": false, "confidence": "S", "linkConfidence": "S", "chainTier": "S", "fatherId": "p2", "birth": { "year": 1950, "placeId": "uk" }, "documents": [{}, {}] },
                { "id": "p2", "name": "Bottleneck", "gen": 2, "quadrant": "q1", "isDirect": true, "isLiving": false, "confidence": "A", "linkConfidence": "A", "chainTier": "A", "fatherId": "p3", "birth": { "year": 1920, "placeId": "uk" } },
                { "id": "p3", "name": "Deep S", "gen": 3, "quadrant": "q1", "isDirect": true, "isLiving": false, "confidence": "S", "linkConfidence": "S", "chainTier": "A", "chainBottleneckId": "p2", "birth": { "year": 1880, "placeId": "uk" }, "documents": [{}, {}] }
            ]
        });

        let line = tool_trace_line(&tree, &json!({ "person_id": "p3" }));
        assert_eq!(line["connected"], true);
        assert_eq!(line["continuousTier"], "A");
        assert_eq!(line["isContinuousS"], false);
        assert_eq!(line["bottlenecksBelowS"].as_array().unwrap().len(), 1);
        assert_eq!(line["bottlenecksBelowS"][0]["id"], "p2");

        let analysis = tool_analyze_ancestry(&tree, &json!({}));
        assert_eq!(analysis["oldestContinuousS"]["id"], "p1");
        assert_eq!(analysis["oldestAncestor"]["id"], "p3");
        assert_eq!(analysis["topBottlenecks"][0]["id"], "p2");
        assert_eq!(
            analysis["topBottlenecks"][0]["individuallySAncestorsCapped"],
            1
        );

        let bns = tool_find_bottlenecks(&tree, &json!({ "target_tier": "S" }));
        assert_eq!(bns["bottlenecks"][0]["id"], "p2");
        assert_eq!(bns["bottlenecks"][0]["alreadyReadyAbove"], 1);
    }

    #[test]
    fn control_atlas_filters_focuses_and_navigates() {
        let tree = json!({
            "meta": { "maxGen": 4 },
            "places": [
                { "id": "oldenburg_de", "name": "Damme, Oldenburg", "country": "Germany" },
                { "id": "sicily_it", "name": "Campofelice, Sicily", "country": "Italy" }
            ],
            "people": [
                { "id": "p_de1", "name": "Johann Meyer", "gen": 4, "quadrant": "q1", "isDirect": true, "isLiving": false, "confidence": "S", "linkConfidence": "S", "chainTier": "S", "birth": { "year": 1820, "placeId": "oldenburg_de" }, "documents": [{ "label": "Baptism 1820" }] },
                { "id": "p_de2", "name": "Anna Feldmann", "gen": 5, "quadrant": "q1", "isDirect": true, "isLiving": false, "confidence": "A", "linkConfidence": "A", "chainTier": "A", "birth": { "year": 1790, "placeId": "oldenburg_de" } },
                { "id": "p_it1", "name": "Antonino Butera", "gen": 6, "quadrant": "q3", "isDirect": true, "isLiving": false, "confidence": "S", "linkConfidence": "S", "chainTier": "S", "birth": { "year": 1840, "placeId": "sicily_it" } }
            ]
        });

        // 1. Filter by demonym ("Germans") -> resolves both German ancestors server-side
        let mut act = None;
        let res = tool_control_atlas(
            &tree,
            &json!({ "action": "filter", "origin": "Germans", "title": "German ancestors" }),
            &mut act,
        );
        assert_eq!(res["applied"], true);
        assert_eq!(res["matchCount"], 2);
        let a = act.expect("filter action produced");
        assert_eq!(a.kind, "filter");
        assert_eq!(a.title, "German ancestors (2)");
        assert_eq!(a.person_ids.unwrap().len(), 2);

        // 2. Focus person with document scan open
        let mut act2 = None;
        let res2 = tool_control_atlas(
            &tree,
            &json!({ "action": "focus_person", "person_id": "p_de1", "open_document_index": 0 }),
            &mut act2,
        );
        assert_eq!(res2["applied"], true);
        let a2 = act2.expect("focus action produced");
        assert_eq!(a2.person_id.as_deref(), Some("p_de1"));
        assert_eq!(a2.open_document_index, Some(0));

        // 3. Navigate to Sicily on map in 1850
        let mut act3 = None;
        let res3 = tool_control_atlas(
            &tree,
            &json!({ "action": "navigate", "region": "sicily", "year": 1850 }),
            &mut act3,
        );
        assert_eq!(res3["applied"], true);
        let a3 = act3.expect("navigate action produced");
        assert_eq!(a3.plate, Some(4));
        assert_eq!(a3.year, Some(1850));
        assert_eq!(a3.view.as_deref(), Some("map"));
    }
}
