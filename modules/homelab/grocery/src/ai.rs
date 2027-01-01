use crate::db::{Item, MissingIngredient, PantryItem, Preference, RecipeIdea, Store, now_ts};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

#[derive(Clone)]
pub struct AiClient {
    pub gemini_key: Option<String>,
    pub model: String,
}

#[derive(Debug, Deserialize)]
pub struct ParsedItem {
    pub name: String,
    #[serde(default)]
    pub qty: String,
    #[serde(default = "default_aisle")]
    pub aisle: String,
    #[serde(default)]
    pub store_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Deserialize)]
pub struct ParsedPref {
    pub pattern: String,
    pub preferred_store: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Deserialize)]
pub struct ParseResponse {
    #[serde(default)]
    pub items: Vec<ParsedItem>,
    #[serde(default)]
    pub preferences: Vec<ParsedPref>,
    #[serde(default)]
    pub reply: String,
}

#[derive(Debug, Deserialize)]
pub struct OptimizedAssignment {
    pub id: i64,
    pub store_id: String,
    #[serde(default = "default_aisle")]
    pub aisle: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub struct OptimizeResponse {
    #[serde(default)]
    pub assignments: Vec<OptimizedAssignment>,
    #[serde(default)]
    pub strategy: String,
    #[serde(default)]
    pub recipes: Vec<AiRecipe>,
}

#[derive(Debug, Deserialize)]
pub struct AiRecipe {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub uses: Vec<String>,
    #[serde(default)]
    pub missing: Vec<MissingIngredient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedPantryItem {
    pub name: String,
    #[serde(default)]
    pub qty: String,
    #[serde(default = "default_location")]
    pub location: String,
    #[serde(default = "default_status")]
    pub status: String, // "plenty" | "low" | "out"
    #[serde(default)]
    pub shelf_life_days: i64,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PantryScanResponse {
    #[serde(default)]
    pub items: Vec<ScannedPantryItem>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptLineItem {
    pub name: String,
    #[serde(default)]
    pub qty: String,
    #[serde(default)]
    pub price: String,
    #[serde(default = "default_aisle")]
    pub aisle: String,
    #[serde(default = "default_location")]
    pub location: String,
    #[serde(default)]
    pub shelf_life_days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptScanResponse {
    #[serde(default)]
    pub store_id: String,
    #[serde(default)]
    pub store_name: String,
    #[serde(default)]
    pub total: String,
    #[serde(default)]
    pub items: Vec<ReceiptLineItem>,
    #[serde(default)]
    pub summary: String,
}

fn default_aisle() -> String {
    "Pantry".to_string()
}

fn default_location() -> String {
    "Fridge".to_string()
}

fn default_status() -> String {
    "plenty".to_string()
}

impl AiClient {
    pub fn from_env() -> Self {
        let key = std::env::var("GROCERY_GEMINI_KEY_FILE")
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .or_else(|| std::env::var("GEMINI_API_KEY").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let model = std::env::var("GROCERY_GEMINI_MODEL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "gemini-2.5-flash".to_string());
        Self {
            gemini_key: key,
            model,
        }
    }

    pub fn enabled(&self) -> bool {
        self.gemini_key.is_some()
    }

    fn call_gemini_parts(&self, system: &str, parts: Vec<Value>) -> Result<String, String> {
        let key = self
            .gemini_key
            .as_deref()
            .ok_or_else(|| "no gemini key".to_string())?;
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            self.model, key
        );
        let body = json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{ "role": "user", "parts": parts }],
            "generationConfig": {
                "temperature": 0.2,
                "responseMimeType": "application/json"
            }
        });
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(35))
            .build();
        let resp: Value = agent
            .post(&url)
            .send_json(body)
            .map_err(|e| format!("gemini http: {e}"))?
            .into_json()
            .map_err(|e| format!("gemini json: {e}"))?;
        let text = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| "gemini empty response".to_string())?;
        Ok(strip_json_fences(text))
    }

    fn call_gemini_json(&self, system: &str, user: &str) -> Result<String, String> {
        self.call_gemini_parts(system, vec![json!({ "text": user })])
    }

    pub fn parse_input(
        &self,
        raw: &str,
        stores: &[Store],
        prefs: &[Preference],
        current_items: &[Item],
        max_stops: i64,
    ) -> ParseResponse {
        let enabled_stores: Vec<&Store> = stores.iter().filter(|s| s.enabled).collect();
        let valid_ids: HashSet<&str> = stores.iter().map(|s| s.id.as_str()).collect();
        let default_store = enabled_stores
            .iter()
            .find(|s| s.tier == "near")
            .or_else(|| enabled_stores.first())
            .map(|s| s.id.as_str())
            .unwrap_or("aldi");

        if self.enabled() {
            let system = "You are a sharp household grocery assistant for a family in South Jersey.
Parse freeform user messages into grocery items and/or store preferences, and route each item to the BEST enabled store minimizing physical trips while balancing price and quality.
Rules:
- Whole Foods (`whole_foods`) is Prime delivery (0 physical trips — great for organic produce, 365 dairy/staples, bakery, seafood).
- Online (`online`) is 0 physical trips — AUTOMATICALLY evaluate whether spices, bulk pantry staples (nuts, grains, seeds, flours, tea/coffee, oils), or specialty ingredients have a clearly better quality or $/unit option online (e.g., Penzeys, Burlap & Barrel, Diaspora Co., Amazon Subscribe & Save, Vitacost, Azure Standard). If `online` is enabled and an online option is meaningfully fresher or cheaper, route it to `online` and name the specific recommended online vendor + why in `reason`!
- Near stores: Aldi (best everyday prices), ShopRite (full supermarket/deli/sales), Sprouts (produce/natural/butcher), Target (household/cleaning/toiletries/paper goods).
- Far stores: Costco (bulk staples), Wegmans (specialty) — ONLY route to them if enabled=true!
- Respect user preferences strictly when an item matches a preference pattern.
- Prefer consolidating onto stores already present in current_items or delivery (Whole Foods / Online) to stay within max_stops physical stops.
- Aisles must be one of: Produce, Meat & Seafood, Dairy & Eggs, Bakery, Spices & Bulk, Pantry, Frozen, Beverages, Snacks, Household.
- If the user states a standing rule like 'always buy olive oil at costco', emit it in preferences[] too.
- Return STRICT JSON:
{\"items\":[{\"name\":\"Smoked Paprika\",\"qty\":\"1 jar\",\"aisle\":\"Spices & Bulk\",\"store_id\":\"online\",\"reason\":\"Burlap & Barrel / Penzeys · far fresher than supermarket jars\",\"pinned\":false}],\"preferences\":[],\"reply\":\"Short 1-line confirmation\"}";

            let user = json!({
                "message": raw,
                "max_physical_stops": max_stops,
                "stores": stores,
                "preferences": prefs,
                "current_unchecked_items": current_items.iter().filter(|i| !i.checked).map(|i| json!({"name": i.name, "store_id": i.store_id})).collect::<Vec<_>>()
            })
            .to_string();

            if let Ok(txt) = self.call_gemini_json(system, &user)
                && let Ok(mut parsed) = serde_json::from_str::<ParseResponse>(&txt)
            {
                for it in &mut parsed.items {
                    if !valid_ids.contains(it.store_id.as_str()) {
                        it.store_id = default_store.to_string();
                    }
                    if it.aisle.trim().is_empty() {
                        it.aisle = guess_aisle(&it.name).to_string();
                    }
                }
                parsed
                    .preferences
                    .retain(|p| valid_ids.contains(p.preferred_store.as_str()));
                if !parsed.items.is_empty() || !parsed.preferences.is_empty() {
                    return parsed;
                }
            }
        }

        fallback_parse(raw, stores, prefs, default_store)
    }

    pub fn optimize_and_recipes(
        &self,
        stores: &[Store],
        items: &[Item],
        pantry: &[PantryItem],
        prefs: &[Preference],
        max_stops: i64,
    ) -> OptimizeResponse {
        let unchecked: Vec<&Item> = items.iter().filter(|i| !i.checked).collect();
        if unchecked.is_empty() && pantry.is_empty() {
            return OptimizeResponse {
                assignments: vec![],
                strategy: "List is empty — add items or snap your fridge/receipt to get started.".into(),
                recipes: vec![],
            };
        }
        let valid_ids: HashSet<&str> = stores.iter().map(|s| s.id.as_str()).collect();
        let enabled_ids: HashSet<&str> = stores
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.as_str())
            .collect();

        if self.enabled() {
            let now = now_ts();
            let pantry_summary: Vec<Value> = pantry
                .iter()
                .map(|p| {
                    let days_left = if p.est_expires_at > 0 {
                        Some((p.est_expires_at - now) / 86_400)
                    } else {
                        None
                    };
                    json!({
                        "name": p.name,
                        "qty": p.qty,
                        "location": p.location,
                        "status": p.status,
                        "est_days_left": days_left
                    })
                })
                .collect();

            let system = "You are a household grocery trip optimizer & meal planner for a family in South Jersey.
Given the current unchecked grocery list, fuzzy on-hand fridge/pantry inventory, enabled stores, user preferences, and max_physical_stops:
1) Re-assign every unpinned shopping list item (pinned=false) to an ENABLED store to minimize total physical trips (<= max_physical_stops; `whole_foods` and `online` count as 0 physical trips!) while maximizing quality and value and respecting preferences.
2) ONLINE SPECIALTY / BULK CHECK: For spices, bulk pantry items (nuts, grains, seeds, flours, coffee/tea, oils), or specialty ingredients, if `online` is enabled and a clearly better quality or $/unit online option exists (Penzeys, Burlap & Barrel, Diaspora Co., Amazon, Vitacost, Azure Standard), route it to `online` and name the specific vendor + why in `reason`.
3) Never reassign items with pinned=true.
4) Write a crisp 1-2 sentence 'strategy' summarizing the trip plan (physical stops + delivery/online), any consolidations made, and a quick heads-up if a shopping list item looks like it's probably already in `pantry`.
5) Suggest 2 to 4 practical weeknight meal ideas combining ingredients on the shopping list AND items already in `pantry` (prioritizing anything in `pantry` with low `est_days_left` so nothing goes to waste!). Only list truly missing ingredients in `missing`, routed to stores the family is already hitting.
Return STRICT JSON:
{\"strategy\":\"1 stop (Aldi) + Whole Foods delivery + 1 online spice pick. Note: you likely already have eggs in the fridge.\",\"assignments\":[{\"id\":1,\"store_id\":\"online\",\"aisle\":\"Spices & Bulk\",\"reason\":\"Penzeys / Burlap & Barrel · much fresher whole spices\"}],\"recipes\":[{\"title\":\"Sheet-Pan Chicken Tacos\",\"summary\":\"Uses chicken thighs on your list + avocados in your fridge (use soon!)\",\"uses\":[\"Chicken thighs\",\"Avocados\"],\"missing\":[{\"name\":\"Corn tortillas\",\"qty\":\"1 pack\",\"aisle\":\"Bakery\",\"store_id\":\"aldi\"}]}]}";

            let user = json!({
                "max_physical_stops": max_stops,
                "stores": stores,
                "preferences": prefs,
                "items": unchecked,
                "pantry_on_hand_fuzzy": pantry_summary
            })
            .to_string();

            if let Ok(txt) = self.call_gemini_json(system, &user)
                && let Ok(mut opt) = serde_json::from_str::<OptimizeResponse>(&txt)
            {
                opt.assignments.retain(|a| {
                    valid_ids.contains(a.store_id.as_str())
                        && enabled_ids.contains(a.store_id.as_str())
                });
                for r in &mut opt.recipes {
                    for m in &mut r.missing {
                        if !enabled_ids.contains(m.store_id.as_str()) {
                            m.store_id = enabled_ids
                                .iter()
                                .next()
                                .copied()
                                .unwrap_or("aldi")
                                .to_string();
                        }
                    }
                }
                if !opt.strategy.is_empty() || !opt.assignments.is_empty() || !opt.recipes.is_empty() {
                    return opt;
                }
            }
        }

        fallback_optimize(stores, &unchecked, prefs, max_stops)
    }

    pub fn scan_pantry_photo(
        &self,
        mime_type: &str,
        base64_data: &str,
        location_hint: &str,
    ) -> Result<PantryScanResponse, String> {
        if !self.enabled() {
            return Err("Gemini API key not configured for photo scanning".into());
        }
        let system = "You are a sharp kitchen vision assistant. Look closely at this photo of a fridge, pantry, freezer, or spice rack and list every food/grocery item you can reasonably identify.
Rules:
- Use clean everyday grocery names (e.g. 'Whole milk', 'Eggs', 'Baby spinach', 'Greek yogurt', 'Smoked paprika').
- Estimate rough visible quantity in `qty` (e.g. 'half gallon', '~4 left', '1 bag', 'almost empty').
- Set `location` to one of: Fridge, Pantry, Freezer, Spices (defaulting to the user's location_hint if sensible).
- Set `status` to 'low' if a container looks <= 25% full or nearly out, otherwise 'plenty'.
- Estimate realistic remaining `shelf_life_days` from today (e.g. leafy greens 4, berries 4, milk 7, eggs 18, yogurt 10, cheddar 21, condiments 90, dry pasta/spices 180, frozen 90). Use 0 only if non-perishable household item.
- Keep `notes` brief (e.g. 'looks almost empty', 'opened bag').
- Return STRICT JSON:
{\"items\":[{\"name\":\"Eggs\",\"qty\":\"~5 left\",\"location\":\"Fridge\",\"status\":\"low\",\"shelf_life_days\":14,\"notes\":\"less than half a dozen\"}],\"summary\":\"Spotted 9 items in your fridge (eggs and milk look low).\"}";

        let parts = vec![
            json!({ "text": format!("Location hint: {location_hint}. Identify what is on hand.") }),
            json!({ "inlineData": { "mimeType": mime_type, "data": base64_data } }),
        ];
        let txt = self.call_gemini_parts(system, parts)?;
        serde_json::from_str::<PantryScanResponse>(&txt)
            .map_err(|e| format!("parse vision json: {e}"))
    }

    pub fn scan_receipt_photo(
        &self,
        mime_type: &str,
        base64_data: &str,
        stores: &[Store],
    ) -> Result<ReceiptScanResponse, String> {
        if !self.enabled() {
            return Err("Gemini API key not configured for receipt scanning".into());
        }
        let store_ids: Vec<&str> = stores.iter().map(|s| s.id.as_str()).collect();
        let system = format!(
            "You are an expert grocery receipt parser. Extract the store, total, and every purchased grocery item from this receipt image.
Rules:
- Expand cryptic receipt abbreviations into clean human grocery names (e.g. 'ORG BBY SPNCH' -> 'Organic baby spinach', '365 OAT MLK' -> 'Oat milk', 'CHKN THGHS' -> 'Chicken thighs').
- Map `store_id` to one of {:?} if it matches, otherwise '' and put the printed store name in `store_name`.
- Skip tax, bag fees, discounts, and non-item subtotal lines.
- For each item provide `name`, `qty` (e.g. '1', '2 lbs', '16 oz'), `price` (e.g. '$4.99'), `aisle` (Produce, Meat & Seafood, Dairy & Eggs, Bakery, Spices & Bulk, Pantry, Frozen, Beverages, Snacks, Household), `location` (Fridge, Pantry, Freezer, Spices), and realistic `shelf_life_days` from purchase date (e.g. berries 5, greens 6, fresh chicken/fish 3, milk 10, eggs 21, bread 6, cheese 25, pantry 180, frozen 90, household 0).
- Return STRICT JSON:
{{\"store_id\":\"aldi\",\"store_name\":\"Aldi\",\"total\":\"$47.82\",\"items\":[{{\"name\":\"Strawberries\",\"qty\":\"1 lb\",\"price\":\"$2.49\",\"aisle\":\"Produce\",\"location\":\"Fridge\",\"shelf_life_days\":5}}],\"summary\":\"Parsed 12 items from Aldi ($47.82).\"}}",
            store_ids
        );

        let parts = vec![
            json!({ "text": "Parse this grocery receipt into structured items with shelf life estimates." }),
            json!({ "inlineData": { "mimeType": mime_type, "data": base64_data } }),
        ];
        let txt = self.call_gemini_parts(&system, parts)?;
        serde_json::from_str::<ReceiptScanResponse>(&txt)
            .map_err(|e| format!("parse receipt json: {e}"))
    }
}

fn strip_json_fences(s: &str) -> String {
    let t = s.trim();
    if let Some(rest) = t.strip_prefix("```json") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim().to_string()
    } else if let Some(rest) = t.strip_prefix("```") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim().to_string()
    } else {
        t.to_string()
    }
}

pub fn guess_aisle(name: &str) -> &'static str {
    let l = name.to_lowercase();
    if [
        "spice", "cumin", "paprika", "oregano", "cinnamon", "peppercorn", "turmeric", "saffron",
        "cardamom", "coriander", "cayenne", "nutmeg", "clove", "garam", "za'atar", "zaatar",
        "sumac", "vanilla bean", "matcha", "nutritional yeast", "chia", "flax", "hemp", "bulk",
        "curry powder", "chili powder", "thyme", "rosemary", "bay leaf", "star anise",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        "Spices & Bulk"
    } else if [
        "apple", "banana", "berr", "strawberr", "blueberr", "avocado", "onion", "garlic",
        "tomato", "lettuce", "spinach", "broccoli", "carrot", "pepper", "cilantro", "lime",
        "lemon", "potato", "mushroom", "cucumber", "herb", "salad", "fruit", "produce",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        "Produce"
    } else if [
        "chicken", "beef", "steak", "pork", "salmon", "shrimp", "fish", "turkey", "bacon",
        "sausage", "ground", "meat", "deli",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        "Meat & Seafood"
    } else if ["milk", "egg", "butter", "cheese", "yogurt", "cream", "kefir", "cottage"]
        .iter()
        .any(|k| l.contains(k))
    {
        "Dairy & Eggs"
    } else if ["bread", "sourdough", "bagel", "tortilla", "bun", "roll", "croissant", "muffin"]
        .iter()
        .any(|k| l.contains(k))
    {
        "Bakery"
    } else if ["frozen", "ice cream", "pizza", "waffle", "edamame", "peas"]
        .iter()
        .any(|k| l.contains(k))
    {
        "Frozen"
    } else if [
        "soap", "detergent", "paper towel", "toilet paper", "trash bag", "sponge", "foil",
        "ziploc", "shampoo", "toothpaste", "diaper", "wipe", "clean", "tissue",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        "Household"
    } else if ["coffee", "tea", "seltzer", "sparkling", "juice", "soda", "water", "beer", "wine"]
        .iter()
        .any(|k| l.contains(k))
    {
        "Beverages"
    } else if ["chip", "cracker", "pretzel", "popcorn", "nut", "almond", "chocolate", "cookie", "bar"]
        .iter()
        .any(|k| l.contains(k))
    {
        "Snacks"
    } else {
        "Pantry"
    }
}

fn fallback_store_for(
    name: &str,
    aisle: &str,
    stores: &[Store],
    prefs: &[Preference],
    default_store: &str,
) -> (String, String) {
    let low = name.to_lowercase();
    let enabled: HashSet<&str> = stores
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.id.as_str())
        .collect();
    for p in prefs {
        if low.contains(&p.pattern) && enabled.contains(p.preferred_store.as_str()) {
            return (p.preferred_store.clone(), format!("Saved preference ({})", p.pattern));
        }
    }
    if aisle == "Spices & Bulk" && enabled.contains("online") {
        return (
            "online".into(),
            "Online (Penzeys / Burlap & Barrel / Amazon bulk) · fresher & better $/oz".into(),
        );
    }
    if aisle == "Household" && enabled.contains("target") {
        return ("target".into(), "Target · household".into());
    }
    if (aisle == "Produce" || aisle == "Meat & Seafood" || aisle == "Bakery")
        && enabled.contains("whole_foods")
    {
        return ("whole_foods".into(), "Whole Foods · delivery quality".into());
    }
    if enabled.contains("aldi") {
        return ("aldi".into(), "Aldi · best everyday price".into());
    }
    (default_store.into(), "Auto-routed".into())
}

fn fallback_parse(
    raw: &str,
    stores: &[Store],
    prefs: &[Preference],
    default_store: &str,
) -> ParseResponse {
    let mut items = Vec::new();
    for chunk in raw.split([',', '\n', ';']) {
        let piece = chunk.trim().trim_start_matches(['-', '*', '•']).trim();
        if piece.is_empty() {
            continue;
        }
        let aisle = guess_aisle(piece).to_string();
        let (store_id, reason) = fallback_store_for(piece, &aisle, stores, prefs, default_store);
        items.push(ParsedItem {
            name: piece.to_string(),
            qty: String::new(),
            aisle,
            store_id,
            reason,
            pinned: false,
        });
    }
    let reply = format!("Added {} item(s).", items.len());
    ParseResponse {
        items,
        preferences: vec![],
        reply,
    }
}

fn fallback_optimize(
    stores: &[Store],
    unchecked: &[&Item],
    prefs: &[Preference],
    max_stops: i64,
) -> OptimizeResponse {
    let default_store = stores
        .iter()
        .find(|s| s.enabled && s.tier == "near")
        .or_else(|| stores.iter().find(|s| s.enabled))
        .map(|s| s.id.as_str())
        .unwrap_or("aldi");
    let mut assignments = Vec::new();
    for it in unchecked {
        if it.pinned {
            continue;
        }
        let aisle = guess_aisle(&it.name).to_string();
        let (store_id, reason) = fallback_store_for(&it.name, &aisle, stores, prefs, default_store);
        assignments.push(OptimizedAssignment {
            id: it.id,
            store_id,
            aisle,
            reason,
        });
    }
    OptimizeResponse {
        assignments,
        strategy: format!(
            "Grouped across enabled stores (target ≤ {} physical stops + delivery/online).",
            max_stops
        ),
        recipes: vec![],
    }
}

pub fn ai_recipes_to_db(list: Vec<AiRecipe>) -> Vec<RecipeIdea> {
    list.into_iter()
        .enumerate()
        .map(|(i, r)| RecipeIdea {
            id: (i + 1) as i64,
            title: r.title,
            summary: r.summary,
            uses: r.uses,
            missing: r.missing,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn spices_route_to_online_and_pantry_persists() {
        let dir = std::env::temp_dir().join(format!("grocery-test-{}", now_ts()));
        let db = Db::open(&dir.join("test.db")).unwrap();
        let stores = db.stores().unwrap();
        assert!(stores.iter().any(|s| s.id == "online"));

        let ai = AiClient {
            gemini_key: None,
            model: "gemini-2.5-flash".into(),
        };
        let parsed = ai.parse_input("smoked paprika, dish soap, avocados", &stores, &[], &[], 2);
        assert_eq!(parsed.items.len(), 3);
        assert_eq!(parsed.items[0].store_id, "online");
        assert_eq!(parsed.items[1].store_id, "target");
        assert_eq!(parsed.items[2].store_id, "whole_foods");

        db.upsert_pantry("Eggs", "~4 left", "Fridge", "low", "fridge_photo", "high", Some(14), "")
            .unwrap();
        assert_eq!(db.pantry().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
