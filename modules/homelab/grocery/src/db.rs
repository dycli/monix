use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Store {
    pub id: String,
    pub name: String,
    pub tier: String, // "delivery" | "near" | "far"
    pub enabled: bool,
    pub color: String,
    pub note: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub qty: String,
    pub aisle: String,
    pub store_id: String,
    pub pinned: bool,
    pub reason: String,
    pub checked: bool,
    pub added_by: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PantryItem {
    pub id: i64,
    pub name: String,
    pub qty: String,
    pub location: String,   // "Fridge" | "Pantry" | "Freezer" | "Spices"
    pub status: String,     // "plenty" | "low" | "out"
    pub source: String,     // "fridge_photo" | "receipt" | "manual"
    pub confidence: String, // "high" | "medium" | "fuzzy"
    pub bought_at: i64,
    pub est_expires_at: i64, // 0 if non-perishable / unknown
    pub notes: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptLog {
    pub id: i64,
    pub store_id: String,
    pub store_name: String,
    pub total: String,
    pub item_count: i64,
    pub summary: String,
    pub scanned_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preference {
    pub id: i64,
    pub pattern: String,
    pub preferred_store: String,
    pub note: String,
    pub source: String, // "manual" | "learned"
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Staple {
    pub id: i64,
    pub name: String,
    pub default_qty: String,
    pub aisle: String,
    pub preferred_store: String,
    pub buy_count: i64,
    pub last_bought: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingIngredient {
    pub name: String,
    pub qty: String,
    pub aisle: String,
    pub store_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeIdea {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub uses: Vec<String>,
    pub missing: Vec<MissingIngredient>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppState {
    pub stores: Vec<Store>,
    pub items: Vec<Item>,
    pub pantry: Vec<PantryItem>,
    pub receipts: Vec<ReceiptLog>,
    pub preferences: Vec<Preference>,
    pub staples: Vec<Staple>,
    pub recipes: Vec<RecipeIdea>,
    pub strategy: String,
    pub max_stops: i64,
    pub ai_enabled: bool,
    pub now_ts: i64,
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS stores (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                tier TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                color TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                sort_order INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                qty TEXT NOT NULL DEFAULT '',
                aisle TEXT NOT NULL DEFAULT 'Pantry',
                store_id TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                reason TEXT NOT NULL DEFAULT '',
                checked INTEGER NOT NULL DEFAULT 0,
                added_by TEXT NOT NULL DEFAULT 'web',
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS pantry (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                qty TEXT NOT NULL DEFAULT '',
                location TEXT NOT NULL DEFAULT 'Fridge',
                status TEXT NOT NULL DEFAULT 'plenty',
                source TEXT NOT NULL DEFAULT 'manual',
                confidence TEXT NOT NULL DEFAULT 'medium',
                bought_at INTEGER NOT NULL DEFAULT 0,
                est_expires_at INTEGER NOT NULL DEFAULT 0,
                notes TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS receipts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                store_id TEXT NOT NULL DEFAULT '',
                store_name TEXT NOT NULL DEFAULT '',
                total TEXT NOT NULL DEFAULT '',
                item_count INTEGER NOT NULL DEFAULT 0,
                summary TEXT NOT NULL DEFAULT '',
                scanned_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS preferences (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                pattern TEXT NOT NULL UNIQUE,
                preferred_store TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT 'manual',
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS staples (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                default_qty TEXT NOT NULL DEFAULT '',
                aisle TEXT NOT NULL DEFAULT 'Pantry',
                preferred_store TEXT NOT NULL DEFAULT 'aldi',
                buy_count INTEGER NOT NULL DEFAULT 1,
                last_bought INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS recipes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                summary TEXT NOT NULL,
                uses_json TEXT NOT NULL,
                missing_json TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS meta (
                k TEXT PRIMARY KEY,
                v TEXT NOT NULL
            );
            ",
        )?;

        let defaults = [
            (
                "whole_foods",
                "Whole Foods",
                "delivery",
                1,
                "#2d6a4f",
                "Prime delivery (0 trips) — organic produce, 365 dairy/staples, bakery, seafood",
                1,
            ),
            (
                "online",
                "Online (Spices / Bulk)",
                "delivery",
                1,
                "#7c3aed",
                "0 trips — fresher whole spices (Penzeys, Burlap & Barrel, Diaspora Co.), bulk pantry/nuts/oils (Amazon, Vitacost, Azure Standard), specialty items",
                2,
            ),
            (
                "aldi",
                "Aldi",
                "near",
                1,
                "#1d4ed8",
                "Near · best everyday prices — berries, eggs, cheese, pantry staples, snacks",
                3,
            ),
            (
                "shoprite",
                "ShopRite",
                "near",
                1,
                "#b91c1c",
                "Near · full supermarket — deli, name-brand items, weekly sales, meat",
                4,
            ),
            (
                "sprouts",
                "Sprouts",
                "near",
                1,
                "#3f6212",
                "Near · quality produce, bulk bins, natural/specialty items, butcher",
                5,
            ),
            (
                "target",
                "Target",
                "near",
                1,
                "#dc2626",
                "Near · household, cleaning, paper goods, toiletries, baby/pet, Good & Gather",
                6,
            ),
            (
                "costco",
                "Costco",
                "far",
                0,
                "#0369a1",
                "Further · bulk staples, olive oil, meat packs, paper goods, rotisserie",
                7,
            ),
            (
                "wegmans",
                "Wegmans",
                "far",
                0,
                "#7c2d12",
                "Further · specialty cheese, bakery, prepared foods, butcher, wide selection",
                8,
            ),
        ];
        for (id, name, tier, enabled, color, note, sort_order) in defaults {
            self.conn.execute(
                "INSERT OR IGNORE INTO stores (id, name, tier, enabled, color, note, sort_order) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, name, tier, enabled, color, note, sort_order],
            )?;
        }

        self.conn.execute(
            "INSERT OR IGNORE INTO meta (k, v) VALUES ('max_stops', '2')",
            [],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO meta (k, v) VALUES ('strategy', 'Add items above, snap your fridge/receipt, or drop notes in Matrix #grocery.')",
            [],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, k: &str, default: &str) -> String {
        self.conn
            .query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| default.to_string())
    }

    pub fn set_meta(&self, k: &str, v: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![k, v],
        )?;
        Ok(())
    }

    pub fn stores(&self) -> rusqlite::Result<Vec<Store>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, tier, enabled, color, note, sort_order FROM stores ORDER BY sort_order, name",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Store {
                id: r.get(0)?,
                name: r.get(1)?,
                tier: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
                color: r.get(4)?,
                note: r.get(5)?,
                sort_order: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn set_store_enabled(&self, id: &str, enabled: bool) -> rusqlite::Result<bool> {
        let n = self.conn.execute(
            "UPDATE stores SET enabled = ?1 WHERE id = ?2",
            params![if enabled { 1 } else { 0 }, id],
        )?;
        Ok(n > 0)
    }

    pub fn items(&self) -> rusqlite::Result<Vec<Item>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, qty, aisle, store_id, pinned, reason, checked, added_by, created_at
             FROM items ORDER BY checked ASC, store_id ASC, aisle ASC, id DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Item {
                id: r.get(0)?,
                name: r.get(1)?,
                qty: r.get(2)?,
                aisle: r.get(3)?,
                store_id: r.get(4)?,
                pinned: r.get::<_, i64>(5)? != 0,
                reason: r.get(6)?,
                checked: r.get::<_, i64>(7)? != 0,
                added_by: r.get(8)?,
                created_at: r.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub fn add_item(
        &self,
        name: &str,
        qty: &str,
        aisle: &str,
        store_id: &str,
        pinned: bool,
        reason: &str,
        added_by: &str,
    ) -> rusqlite::Result<i64> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM items WHERE lower(name) = lower(?1) AND checked = 0 LIMIT 1",
                [name.trim()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            if !qty.trim().is_empty() {
                self.conn
                    .execute("UPDATE items SET qty = ?1 WHERE id = ?2", params![qty.trim(), id])?;
            }
            if pinned {
                self.conn.execute(
                    "UPDATE items SET store_id = ?1, pinned = 1, reason = ?2 WHERE id = ?3",
                    params![store_id, reason, id],
                )?;
            }
            return Ok(id);
        }
        self.conn.execute(
            "INSERT INTO items (name, qty, aisle, store_id, pinned, reason, checked, added_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)",
            params![
                name.trim(),
                qty.trim(),
                aisle.trim(),
                store_id,
                if pinned { 1 } else { 0 },
                reason.trim(),
                added_by,
                now_ts()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_item(
        &self,
        id: i64,
        checked: Option<bool>,
        store_id: Option<&str>,
        qty: Option<&str>,
        aisle: Option<&str>,
        learn_pref: bool,
    ) -> rusqlite::Result<bool> {
        let cur: Option<(String, String)> = self
            .conn
            .query_row("SELECT name, store_id FROM items WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((name, old_store)) = cur else {
            return Ok(false);
        };
        if let Some(c) = checked {
            self.conn.execute(
                "UPDATE items SET checked = ?1 WHERE id = ?2",
                params![if c { 1 } else { 0 }, id],
            )?;
        }
        if let Some(s) = store_id {
            self.conn.execute(
                "UPDATE items SET store_id = ?1, pinned = 1, reason = 'Your pick' WHERE id = ?2",
                params![s, id],
            )?;
            if learn_pref && s != old_store {
                let _ = self.upsert_preference(&name.to_lowercase(), s, "Learned from manual move", "learned");
            }
        }
        if let Some(q) = qty {
            self.conn
                .execute("UPDATE items SET qty = ?1 WHERE id = ?2", params![q.trim(), id])?;
        }
        if let Some(a) = aisle {
            self.conn
                .execute("UPDATE items SET aisle = ?1 WHERE id = ?2", params![a.trim(), id])?;
        }
        Ok(true)
    }

    pub fn check_matching_item(&self, purchased_name: &str) -> rusqlite::Result<bool> {
        let low = purchased_name.trim().to_lowercase();
        if low.len() < 3 {
            return Ok(false);
        }
        let items = self.items()?;
        for it in items.into_iter().filter(|i| !i.checked) {
            let il = it.name.to_lowercase();
            if il == low || il.contains(&low) || low.contains(&il) {
                self.conn
                    .execute("UPDATE items SET checked = 1 WHERE id = ?1", [it.id])?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn apply_optimization(
        &self,
        id: i64,
        store_id: &str,
        aisle: &str,
        reason: &str,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE items SET store_id = ?1, aisle = ?2, reason = ?3 WHERE id = ?4 AND checked = 0 AND pinned = 0",
            params![store_id, aisle, reason, id],
        )?;
        Ok(())
    }

    pub fn delete_item(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.conn.execute("DELETE FROM items WHERE id = ?1", [id])? > 0)
    }

    pub fn record_staple(&self, name: &str, qty: &str, aisle: &str, store_id: &str) -> rusqlite::Result<()> {
        let now = now_ts();
        self.conn.execute(
            "INSERT INTO staples (name, default_qty, aisle, preferred_store, buy_count, last_bought)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)
             ON CONFLICT(name) DO UPDATE SET
               buy_count = staples.buy_count + 1,
               last_bought = excluded.last_bought,
               preferred_store = excluded.preferred_store,
               aisle = excluded.aisle,
               default_qty = CASE WHEN excluded.default_qty != '' THEN excluded.default_qty ELSE staples.default_qty END",
            params![name.trim(), qty.trim(), aisle.trim(), store_id, now],
        )?;
        Ok(())
    }

    pub fn clear_checked(&self) -> rusqlite::Result<usize> {
        let mut st = self.conn.prepare(
            "SELECT name, qty, aisle, store_id FROM items WHERE checked = 1",
        )?;
        let checked_items: Vec<(String, String, String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .filter_map(Result::ok)
            .collect();
        for (name, qty, aisle, store_id) in &checked_items {
            let _ = self.record_staple(name, qty, aisle, store_id);
        }
        let n = self.conn.execute("DELETE FROM items WHERE checked = 1", [])?;
        Ok(n)
    }

    // --- Fuzzy On-Hand Inventory (Pantry / Fridge / Freezer / Spices) ---

    pub fn pantry(&self) -> rusqlite::Result<Vec<PantryItem>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, qty, location, status, source, confidence, bought_at, est_expires_at, notes, updated_at
             FROM pantry
             ORDER BY
               CASE WHEN status = 'low' THEN 0 ELSE 1 END,
               CASE WHEN est_expires_at > 0 THEN est_expires_at ELSE 9999999999 END ASC,
               updated_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PantryItem {
                id: r.get(0)?,
                name: r.get(1)?,
                qty: r.get(2)?,
                location: r.get(3)?,
                status: r.get(4)?,
                source: r.get(5)?,
                confidence: r.get(6)?,
                bought_at: r.get(7)?,
                est_expires_at: r.get(8)?,
                notes: r.get(9)?,
                updated_at: r.get(10)?,
            })
        })?;
        rows.collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_pantry(
        &self,
        name: &str,
        qty: &str,
        location: &str,
        status: &str,
        source: &str,
        confidence: &str,
        shelf_life_days: Option<i64>,
        notes: &str,
    ) -> rusqlite::Result<()> {
        let clean = name.trim();
        if clean.is_empty() {
            return Ok(());
        }
        let now = now_ts();
        let exp = shelf_life_days
            .filter(|d| *d > 0)
            .map(|d| now + d * 86_400)
            .unwrap_or(0);
        // Case-insensitive dedup against existing pantry entry
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM pantry WHERE lower(name) = lower(?1) LIMIT 1",
                [clean],
                |r| r.get(0),
            )
            .optional()?;
        let canonical = existing.unwrap_or_else(|| clean.to_string());
        self.conn.execute(
            "INSERT INTO pantry (name, qty, location, status, source, confidence, bought_at, est_expires_at, notes, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(name) DO UPDATE SET
               qty = CASE WHEN excluded.qty != '' THEN excluded.qty ELSE pantry.qty END,
               location = excluded.location,
               status = excluded.status,
               source = excluded.source,
               confidence = excluded.confidence,
               bought_at = CASE WHEN excluded.source = 'receipt' THEN excluded.bought_at ELSE pantry.bought_at END,
               est_expires_at = CASE WHEN excluded.est_expires_at > 0 THEN excluded.est_expires_at ELSE pantry.est_expires_at END,
               notes = CASE WHEN excluded.notes != '' THEN excluded.notes ELSE pantry.notes END,
               updated_at = excluded.updated_at",
            params![
                canonical,
                qty.trim(),
                if location.trim().is_empty() { "Fridge" } else { location.trim() },
                if status.trim().is_empty() { "plenty" } else { status.trim() },
                source,
                confidence,
                now,
                exp,
                notes.trim(),
                now
            ],
        )?;
        Ok(())
    }

    pub fn update_pantry(
        &self,
        id: i64,
        status: Option<&str>,
        qty: Option<&str>,
        extend_days: Option<i64>,
    ) -> rusqlite::Result<bool> {
        let exists: Option<i64> = self
            .conn
            .query_row("SELECT id FROM pantry WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        if exists.is_none() {
            return Ok(false);
        }
        let now = now_ts();
        if let Some(st) = status {
            self.conn.execute(
                "UPDATE pantry SET status = ?1, confidence = 'high', updated_at = ?2 WHERE id = ?3",
                params![st, now, id],
            )?;
        }
        if let Some(q) = qty {
            self.conn.execute(
                "UPDATE pantry SET qty = ?1, updated_at = ?2 WHERE id = ?3",
                params![q.trim(), now, id],
            )?;
        }
        if let Some(days) = extend_days {
            let new_exp = now + days.max(1) * 86_400;
            self.conn.execute(
                "UPDATE pantry SET est_expires_at = ?1, status = 'plenty', confidence = 'high', updated_at = ?2 WHERE id = ?3",
                params![new_exp, now, id],
            )?;
        }
        Ok(true)
    }

    pub fn delete_pantry(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.conn.execute("DELETE FROM pantry WHERE id = ?1", [id])? > 0)
    }

    pub fn log_receipt(
        &self,
        store_id: &str,
        store_name: &str,
        total: &str,
        item_count: i64,
        summary: &str,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO receipts (store_id, store_name, total, item_count, summary, scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![store_id, store_name, total, item_count, summary, now_ts()],
        )?;
        Ok(())
    }

    pub fn receipts(&self) -> rusqlite::Result<Vec<ReceiptLog>> {
        let mut st = self.conn.prepare(
            "SELECT id, store_id, store_name, total, item_count, summary, scanned_at
             FROM receipts ORDER BY scanned_at DESC LIMIT 15",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ReceiptLog {
                id: r.get(0)?,
                store_id: r.get(1)?,
                store_name: r.get(2)?,
                total: r.get(3)?,
                item_count: r.get(4)?,
                summary: r.get(5)?,
                scanned_at: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    // --- Preferences, Staples, Recipes ---

    pub fn preferences(&self) -> rusqlite::Result<Vec<Preference>> {
        let mut st = self.conn.prepare(
            "SELECT id, pattern, preferred_store, note, source, updated_at FROM preferences ORDER BY source ASC, updated_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Preference {
                id: r.get(0)?,
                pattern: r.get(1)?,
                preferred_store: r.get(2)?,
                note: r.get(3)?,
                source: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    pub fn upsert_preference(
        &self,
        pattern: &str,
        preferred_store: &str,
        note: &str,
        source: &str,
    ) -> rusqlite::Result<()> {
        let pat = pattern.trim().to_lowercase();
        if pat.is_empty() {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO preferences (pattern, preferred_store, note, source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(pattern) DO UPDATE SET
               preferred_store = excluded.preferred_store,
               note = CASE WHEN excluded.note != '' THEN excluded.note ELSE preferences.note END,
               source = excluded.source,
               updated_at = excluded.updated_at",
            params![pat, preferred_store, note.trim(), source, now_ts()],
        )?;
        Ok(())
    }

    pub fn delete_preference(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.conn.execute("DELETE FROM preferences WHERE id = ?1", [id])? > 0)
    }

    pub fn staples(&self) -> rusqlite::Result<Vec<Staple>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, default_qty, aisle, preferred_store, buy_count, last_bought
             FROM staples ORDER BY buy_count DESC, last_bought DESC LIMIT 40",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Staple {
                id: r.get(0)?,
                name: r.get(1)?,
                default_qty: r.get(2)?,
                aisle: r.get(3)?,
                preferred_store: r.get(4)?,
                buy_count: r.get(5)?,
                last_bought: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn recipes(&self) -> rusqlite::Result<Vec<RecipeIdea>> {
        let mut st = self
            .conn
            .prepare("SELECT id, title, summary, uses_json, missing_json FROM recipes ORDER BY id ASC")?;
        let rows = st.query_map([], |r| {
            let uses_s: String = r.get(3)?;
            let miss_s: String = r.get(4)?;
            Ok(RecipeIdea {
                id: r.get(0)?,
                title: r.get(1)?,
                summary: r.get(2)?,
                uses: serde_json::from_str(&uses_s).unwrap_or_default(),
                missing: serde_json::from_str(&miss_s).unwrap_or_default(),
            })
        })?;
        rows.collect()
    }

    pub fn replace_recipes(&self, ideas: &[RecipeIdea]) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM recipes", [])?;
        let now = now_ts();
        for r in ideas {
            self.conn.execute(
                "INSERT INTO recipes (title, summary, uses_json, missing_json, created_at) VALUES (?1,?2,?3,?4,?5)",
                params![
                    r.title,
                    r.summary,
                    serde_json::to_string(&r.uses).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&r.missing).unwrap_or_else(|_| "[]".into()),
                    now
                ],
            )?;
        }
        Ok(())
    }

    pub fn state(&self, ai_enabled: bool) -> rusqlite::Result<AppState> {
        Ok(AppState {
            stores: self.stores()?,
            items: self.items()?,
            pantry: self.pantry()?,
            receipts: self.receipts()?,
            preferences: self.preferences()?,
            staples: self.staples()?,
            recipes: self.recipes()?,
            strategy: self.get_meta("strategy", ""),
            max_stops: self.get_meta("max_stops", "2").parse().unwrap_or(2),
            ai_enabled,
            now_ts: now_ts(),
        })
    }
}
