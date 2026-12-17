//! SQLite storage (WAL + FTS5), starter feed/watchlist seeding, watchlist
//! matching, multi-source story clustering, and OPML export.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::decisions::{ItemScore, ScoreCandidate};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub site_url: String,
    pub description: String,
    pub kind: String,
    pub category: String,
    pub poll_minutes: i64,
    pub auto_expire_days: i64,
    pub priority: i64,
    pub enabled: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_fetched_at: Option<String>,
    pub last_error: Option<String>,
    pub unread_count: i64,
    pub total_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSource {
    pub title: String,
    pub url: String,
    pub site_url: String,
    pub description: String,
    pub kind: String,
    pub category: String,
    pub poll_minutes: i64,
    pub auto_expire_days: i64,
    pub priority: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourcePatch {
    pub title: Option<String>,
    pub kind: Option<String>,
    pub category: Option<String>,
    pub poll_minutes: Option<i64>,
    pub auto_expire_days: Option<i64>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewItem {
    pub source_id: i64,
    pub guid: String,
    pub url: String,
    pub title: String,
    pub author: String,
    pub summary: String,
    pub content_html: String,
    pub content_text: String,
    pub image_url: String,
    pub media_url: String,
    pub published_at: String,
    pub reading_mins: i64,
    pub item_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchBadge {
    pub id: i64,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemSummary {
    pub id: i64,
    pub source_id: i64,
    pub source_title: String,
    pub source_kind: String,
    pub category: String,
    pub url: String,
    pub title: String,
    pub author: String,
    pub summary: String,
    pub image_url: String,
    pub media_url: String,
    pub published_at: String,
    pub reading_mins: i64,
    pub is_read: bool,
    pub is_starred: bool,
    pub is_archived: bool,
    pub read_progress: f64,
    pub item_kind: String,
    pub watches: Vec<WatchBadge>,
    pub highlight_count: i64,
    pub signal: Option<f64>,
    pub briefing_worthy: Option<f64>,
    pub topic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemDetail {
    #[serde(flatten)]
    pub summary: ItemSummary,
    pub content_html: String,
    pub content_text: String,
    pub full_fetched: bool,
    pub highlights: Vec<Highlight>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watch {
    pub id: i64,
    pub name: String,
    pub terms: String,
    pub color: String,
    pub enabled: bool,
    pub hit_count: i64,
    pub unread_hits: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Highlight {
    pub id: i64,
    pub item_id: i64,
    pub item_title: String,
    pub item_url: String,
    pub source_title: String,
    pub quote: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryCluster {
    pub topic: String,
    pub lead_title: String,
    pub source_count: usize,
    pub item_count: usize,
    pub latest_at: String,
    pub items: Vec<ItemSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Counts {
    pub unread: i64,
    pub today: i64,
    pub starred: i64,
    pub saved: i64,
    pub newsletters_unread: i64,
    pub wire_unread: i64,
    pub feeds_unread: i64,
    pub briefings_unread: i64,
    pub confirmations: i64,
    pub highlights: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemFilter {
    pub view: Option<String>,
    pub kind: Option<String>,
    pub category: Option<String>,
    pub source_id: Option<i64>,
    pub watch_id: Option<i64>,
    pub q: Option<String>,
    pub unread_only: Option<bool>,
    pub starred_only: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub sort: Option<String>,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// One-time startup initialization: creates directories, enables WAL,
    /// runs schema migrations, and seeds starter sources/watches if empty.
    pub fn init(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let store = Self { conn };
        store.migrate()?;
        store.seed_if_empty()?;
        Ok(store)
    }

    /// Lightweight per-request connection open (assumes `Store::init` already ran).
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        Ok(Self { conn })
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                url TEXT NOT NULL UNIQUE,
                site_url TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                kind TEXT NOT NULL DEFAULT 'feed',
                category TEXT NOT NULL DEFAULT 'General',
                poll_minutes INTEGER NOT NULL DEFAULT 30,
                auto_expire_days INTEGER NOT NULL DEFAULT 0,
                priority INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 1,
                etag TEXT,
                last_modified TEXT,
                last_fetched_at TEXT,
                last_error TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                guid TEXT NOT NULL,
                url TEXT NOT NULL DEFAULT '',
                title TEXT NOT NULL,
                author TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                content_html TEXT NOT NULL DEFAULT '',
                content_text TEXT NOT NULL DEFAULT '',
                image_url TEXT NOT NULL DEFAULT '',
                media_url TEXT NOT NULL DEFAULT '',
                published_at TEXT NOT NULL,
                fetched_at TEXT NOT NULL,
                reading_mins INTEGER NOT NULL DEFAULT 1,
                is_read INTEGER NOT NULL DEFAULT 0,
                is_starred INTEGER NOT NULL DEFAULT 0,
                is_archived INTEGER NOT NULL DEFAULT 0,
                read_progress REAL NOT NULL DEFAULT 0.0,
                full_fetched INTEGER NOT NULL DEFAULT 0,
                item_kind TEXT NOT NULL DEFAULT 'feed',
                UNIQUE(source_id, guid)
            );

            CREATE INDEX IF NOT EXISTS idx_items_pub ON items(published_at DESC);
            CREATE INDEX IF NOT EXISTS idx_items_source ON items(source_id, published_at DESC);
            CREATE INDEX IF NOT EXISTS idx_items_read ON items(is_read, published_at DESC);
            CREATE INDEX IF NOT EXISTS idx_items_kind ON items(item_kind, published_at DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
                title,
                author,
                content_text,
                content='items',
                content_rowid='id',
                tokenize='porter unicode61'
            );

            CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
                INSERT INTO items_fts(rowid, title, author, content_text)
                VALUES (new.id, new.title, new.author, new.content_text);
            END;
            CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, title, author, content_text)
                VALUES ('delete', old.id, old.title, old.author, old.content_text);
            END;
            CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE OF title, author, content_text ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, title, author, content_text)
                VALUES ('delete', old.id, old.title, old.author, old.content_text);
                INSERT INTO items_fts(rowid, title, author, content_text)
                VALUES (new.id, new.title, new.author, new.content_text);
            END;

            CREATE TABLE IF NOT EXISTS watches (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                terms TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT '#b0482a',
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS item_watches (
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                watch_id INTEGER NOT NULL REFERENCES watches(id) ON DELETE CASCADE,
                PRIMARY KEY (item_id, watch_id)
            );
            CREATE INDEX IF NOT EXISTS idx_iw_watch ON item_watches(watch_id);

            CREATE TABLE IF NOT EXISTS highlights (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                quote TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS telemetry (
                key TEXT PRIMARY KEY,
                payload TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS item_scores (
                item_id INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
                signal REAL NOT NULL,
                briefing_worthy REAL NOT NULL,
                topic TEXT NOT NULL,
                scored_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_item_scores_signal ON item_scores(signal DESC);",
        )?;
        Ok(())
    }

    fn seed_if_empty(&self) -> rusqlite::Result<()> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))?;
        if count > 0 {
            return Ok(());
        }

        let now = Utc::now().to_rfc3339();
        let starter_sources: &[(&str, &str, &str, &str, &str, i64, i64)] = &[
            // Existing Miniflux newsletters & essays (all 15 preserved!)
            (
                "SemiAnalysis",
                "https://newsletter.semianalysis.com/feed",
                "https://newsletter.semianalysis.com",
                "newsletter",
                "AI & Chips",
                30,
                0,
            ),
            (
                "The Asianometry Newsletter",
                "https://www.asianometry.com/feed",
                "https://www.asianometry.com",
                "newsletter",
                "AI & Chips",
                30,
                0,
            ),
            (
                "The Chip Letter",
                "https://thechipletter.substack.com/feed",
                "https://thechipletter.substack.com",
                "newsletter",
                "AI & Chips",
                30,
                0,
            ),
            (
                "What are you optimizing for?",
                "https://fprox.substack.com/feed",
                "https://fprox.substack.com",
                "newsletter",
                "AI & Chips",
                30,
                0,
            ),
            (
                "Stratechery",
                "https://stratechery.com/feed/",
                "https://stratechery.com",
                "newsletter",
                "Tech & Strategy",
                30,
                0,
            ),
            (
                "ChinaTalk",
                "https://www.chinatalk.media/feed",
                "https://www.chinatalk.media",
                "newsletter",
                "Geopolitics",
                30,
                0,
            ),
            (
                "The Corbett Report",
                "https://corbettreport.substack.com/feed",
                "https://corbettreport.substack.com",
                "newsletter",
                "Geopolitics",
                30,
                0,
            ),
            (
                "Cremieux Recueil",
                "https://www.cremieux.xyz/feed",
                "https://www.cremieux.xyz",
                "newsletter",
                "Ideas & Research",
                30,
                0,
            ),
            (
                "Courtyard Urbanist",
                "https://urbancourtyard.substack.com/feed",
                "https://urbancourtyard.substack.com",
                "newsletter",
                "Ideas & Research",
                30,
                0,
            ),
            (
                "Alt Ordo",
                "https://journal.altordo.com/feed",
                "https://journal.altordo.com",
                "newsletter",
                "Ideas & Liberty",
                30,
                0,
            ),
            (
                "Hickman's Hinterlands",
                "https://shagbark.substack.com/feed",
                "https://shagbark.substack.com",
                "newsletter",
                "Ideas & Liberty",
                30,
                0,
            ),
            (
                "Defend the Enlightenment",
                "https://travis4nh.substack.com/feed",
                "https://travis4nh.substack.com",
                "newsletter",
                "NH & Liberty",
                30,
                0,
            ),
            (
                "Free State Project",
                "https://www.fsp.org/feed/",
                "https://www.fsp.org",
                "feed",
                "NH & Liberty",
                45,
                0,
            ),
            // Existing Miniflux systems/security feeds
            (
                "OpenBSD Journal",
                "https://undeadly.org/cgi?action=rss",
                "https://undeadly.org/",
                "feed",
                "Systems & Security",
                45,
                0,
            ),
            (
                "Qubes OS",
                "https://www.qubes-os.org/feed.xml",
                "https://www.qubes-os.org/",
                "feed",
                "Systems & Security",
                45,
                0,
            ),
            (
                "Flipper Blog",
                "https://blog.flipper.net/rss/",
                "https://blog.flipper.net/",
                "feed",
                "Systems & Security",
                60,
                0,
            ),
            // Live World, Tech, Security & NH Wire (auto-expires unread after 7d)
            (
                "BBC World",
                "https://feeds.bbci.co.uk/news/world/rss.xml",
                "https://www.bbc.com/news/world",
                "wire",
                "World Wire",
                15,
                7,
            ),
            (
                "NPR World",
                "https://feeds.npr.org/1004/rss.xml",
                "https://www.npr.org/sections/world/",
                "wire",
                "World Wire",
                20,
                7,
            ),
            (
                "Ars Technica",
                "https://feeds.arstechnica.com/arstechnica/index",
                "https://arstechnica.com",
                "wire",
                "Tech Wire",
                20,
                7,
            ),
            (
                "Hacker News (120+)",
                "https://hnrss.org/frontpage?points=120",
                "https://news.ycombinator.com",
                "wire",
                "Tech Wire",
                15,
                5,
            ),
            (
                "Lobsters",
                "https://lobste.rs/rss",
                "https://lobste.rs",
                "wire",
                "Tech Wire",
                20,
                7,
            ),
            (
                "New Hampshire Bulletin",
                "https://newhampshirebulletin.com/feed/",
                "https://newhampshirebulletin.com",
                "wire",
                "NH & Liberty",
                30,
                14,
            ),
            (
                "NHPR News",
                "https://www.nhpr.org/nh-news.rss",
                "https://www.nhpr.org",
                "wire",
                "NH & Liberty",
                30,
                14,
            ),
            (
                "CISA Advisories",
                "https://www.cisa.gov/cybersecurity-advisories/all.xml",
                "https://www.cisa.gov/news-events/cybersecurity-advisories",
                "wire",
                "Systems & Security",
                30,
                14,
            ),
            // Built-in virtual sources for saved links & agent briefings
            ("Saved Links", "clip://saved", "", "saved", "Saved", 0, 0),
            (
                "Situation Briefings",
                "briefing://desk",
                "",
                "briefing",
                "Briefings",
                0,
                0,
            ),
        ];

        for &(title, url, site_url, kind, cat, poll_min, expire) in starter_sources {
            self.conn.execute(
                "INSERT OR IGNORE INTO sources
                 (title, url, site_url, kind, category, poll_minutes, auto_expire_days, priority, enabled, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8)",
                params![title, url, site_url, kind, cat, poll_min, expire, now],
            )?;
        }

        let starter_watches: &[(&str, &str, &str)] = &[
            (
                "New Hampshire",
                "New Hampshire, Concord, Manchester, NH House, NH Senate, Free State, Portsmouth, Sununu, Ayotte",
                "#b0482a",
            ),
            (
                "AI & Semiconductors",
                "TSMC, Nvidia, ASML, RISC-V, Anthropic, OpenAI, TPU, semiconductor, lithography, wafer, Blackwell, Claude",
                "#0f766e",
            ),
            (
                "Geopolitics & Flashpoints",
                "Taiwan, China, Iran, NATO, sanctions, export control, nuclear, tariff, strait, Ukraine, missile",
                "#b91c1c",
            ),
            (
                "Security & Systems",
                "OpenBSD, Qubes, NixOS, Rust, zero-day, CVE-, kernel, vulnerability, Framework, WireGuard",
                "#4338ca",
            ),
        ];
        for &(name, terms, color) in starter_watches {
            self.conn.execute(
                "INSERT OR IGNORE INTO watches (name, terms, color, enabled, created_at)
                 VALUES (?1, ?2, ?3, 1, ?4)",
                params![name, terms, color, now],
            )?;
        }

        Ok(())
    }

    pub fn ensure_virtual_source(
        &self,
        url: &str,
        title: &str,
        kind: &str,
        category: &str,
    ) -> rusqlite::Result<i64> {
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM sources WHERE url = ?1", params![url], |r| {
                r.get(0)
            })
            .optional()?
        {
            return Ok(id);
        }
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO sources (title, url, site_url, kind, category, poll_minutes, auto_expire_days, priority, enabled, created_at)
             VALUES (?1, ?2, '', ?3, ?4, 0, 0, 1, 1, ?5)",
            params![title, url, kind, category, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_sources(&self) -> rusqlite::Result<Vec<Source>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.title, s.url, s.site_url, s.description, s.kind, s.category,
                    s.poll_minutes, s.auto_expire_days, s.priority, s.enabled,
                    s.etag, s.last_modified, s.last_fetched_at, s.last_error,
                    COALESCE(SUM(CASE WHEN i.is_read = 0 AND i.is_archived = 0 THEN 1 ELSE 0 END), 0) AS unread_count,
                    COUNT(i.id) AS total_count
             FROM sources s
             LEFT JOIN items i ON i.source_id = s.id
             GROUP BY s.id
             ORDER BY
               CASE s.kind
                 WHEN 'briefing' THEN 0
                 WHEN 'newsletter' THEN 1
                 WHEN 'feed' THEN 2
                 WHEN 'wire' THEN 3
                 WHEN 'saved' THEN 4
                 ELSE 5
               END,
               s.category COLLATE NOCASE,
               s.title COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Source {
                id: r.get(0)?,
                title: r.get(1)?,
                url: r.get(2)?,
                site_url: r.get(3)?,
                description: r.get(4)?,
                kind: r.get(5)?,
                category: r.get(6)?,
                poll_minutes: r.get(7)?,
                auto_expire_days: r.get(8)?,
                priority: r.get(9)?,
                enabled: r.get::<_, i64>(10)? != 0,
                etag: r.get(11)?,
                last_modified: r.get(12)?,
                last_fetched_at: r.get(13)?,
                last_error: r.get(14)?,
                unread_count: r.get(15)?,
                total_count: r.get(16)?,
            })
        })?;
        rows.collect()
    }

    pub fn get_source(&self, id: i64) -> rusqlite::Result<Option<Source>> {
        let sources = self.list_sources()?;
        Ok(sources.into_iter().find(|s| s.id == id))
    }

    pub fn add_source(&self, s: &NewSource) -> rusqlite::Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO sources
             (title, url, site_url, description, kind, category, poll_minutes, auto_expire_days, priority, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10)
             ON CONFLICT(url) DO UPDATE SET
               title = excluded.title,
               site_url = CASE WHEN excluded.site_url != '' THEN excluded.site_url ELSE sources.site_url END,
               kind = excluded.kind,
               category = excluded.category,
               enabled = 1",
            params![
                s.title,
                s.url,
                s.site_url,
                s.description,
                s.kind,
                s.category,
                s.poll_minutes,
                s.auto_expire_days,
                s.priority,
                now
            ],
        )?;
        self.conn.query_row(
            "SELECT id FROM sources WHERE url = ?1",
            params![s.url],
            |r| r.get(0),
        )
    }

    pub fn update_source(&self, id: i64, p: &SourcePatch) -> rusqlite::Result<()> {
        if let Some(ref v) = p.title {
            self.conn.execute(
                "UPDATE sources SET title = ?1 WHERE id = ?2",
                params![v, id],
            )?;
        }
        if let Some(ref v) = p.kind {
            self.conn
                .execute("UPDATE sources SET kind = ?1 WHERE id = ?2", params![v, id])?;
            self.conn.execute(
                "UPDATE items SET item_kind = ?1 WHERE source_id = ?2 AND item_kind != 'confirmation'",
                params![v, id],
            )?;
        }
        if let Some(ref v) = p.category {
            self.conn.execute(
                "UPDATE sources SET category = ?1 WHERE id = ?2",
                params![v, id],
            )?;
        }
        if let Some(v) = p.poll_minutes {
            self.conn.execute(
                "UPDATE sources SET poll_minutes = ?1 WHERE id = ?2",
                params![v, id],
            )?;
        }
        if let Some(v) = p.auto_expire_days {
            self.conn.execute(
                "UPDATE sources SET auto_expire_days = ?1 WHERE id = ?2",
                params![v, id],
            )?;
        }
        if let Some(v) = p.enabled {
            self.conn.execute(
                "UPDATE sources SET enabled = ?1 WHERE id = ?2",
                params![i64::from(v), id],
            )?;
        }
        Ok(())
    }

    pub fn delete_source(&self, id: i64) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM sources WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn due_sources(&self, force: bool) -> rusqlite::Result<Vec<Source>> {
        let now = Utc::now();
        let all = self.list_sources()?;
        Ok(all
            .into_iter()
            .filter(|s| {
                if !s.enabled || s.poll_minutes <= 0 {
                    return false;
                }
                if !s.url.starts_with("http://") && !s.url.starts_with("https://") {
                    return false;
                }
                if force {
                    return true;
                }
                match &s.last_fetched_at {
                    None => true,
                    Some(ts) => DateTime::parse_from_rfc3339(ts)
                        .map(|dt| {
                            now.signed_duration_since(dt.with_timezone(&Utc))
                                >= Duration::minutes(s.poll_minutes)
                        })
                        .unwrap_or(true),
                }
            })
            .collect())
    }

    pub fn record_fetch_status(
        &self,
        source_id: i64,
        etag: Option<&str>,
        last_modified: Option<&str>,
        error: Option<&str>,
    ) -> rusqlite::Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE sources
             SET etag = COALESCE(?2, etag),
                 last_modified = COALESCE(?3, last_modified),
                 last_fetched_at = ?4,
                 last_error = ?5
             WHERE id = ?1",
            params![source_id, etag, last_modified, now, error],
        )?;
        Ok(())
    }

    pub fn active_watches(&self) -> rusqlite::Result<Vec<(i64, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, terms FROM watches WHERE enabled = 1")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    pub fn upsert_item(&self, item: &NewItem) -> rusqlite::Result<(i64, bool)> {
        let watches = self.active_watches()?;
        self.upsert_item_with_watches(item, &watches)
    }

    pub fn upsert_item_with_watches(
        &self,
        item: &NewItem,
        watches: &[(i64, String)],
    ) -> rusqlite::Result<(i64, bool)> {
        let now = Utc::now().to_rfc3339();
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM items WHERE source_id = ?1 AND guid = ?2",
                params![item.source_id, item.guid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return Ok((id, false));
        }

        self.conn.execute(
            "INSERT INTO items
             (source_id, guid, url, title, author, summary, content_html, content_text,
              image_url, media_url, published_at, fetched_at, reading_mins, item_kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                item.source_id,
                item.guid,
                item.url,
                item.title,
                item.author,
                item.summary,
                item.content_html,
                item.content_text,
                item.image_url,
                item.media_url,
                item.published_at,
                now,
                item.reading_mins.max(1),
                item.item_kind
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.apply_watches_with(id, &item.title, &item.summary, &item.content_text, watches)?;
        Ok((id, true))
    }

    pub fn update_item_full_content(
        &self,
        item_id: i64,
        content_html: &str,
        content_text: &str,
        image_url: Option<&str>,
        reading_mins: i64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE items
             SET content_html = ?2,
                 content_text = ?3,
                 image_url = CASE WHEN (?4 IS NOT NULL AND ?4 != '' AND image_url = '') THEN ?4 ELSE image_url END,
                 reading_mins = ?5,
                 full_fetched = 1
             WHERE id = ?1",
            params![item_id, content_html, content_text, image_url, reading_mins.max(1)],
        )?;
        if let Some((title, summary)) = self
            .conn
            .query_row(
                "SELECT title, summary FROM items WHERE id = ?1",
                params![item_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            self.apply_watches_to_item(item_id, &title, &summary, content_text)?;
        }
        Ok(())
    }

    pub fn update_item_state(
        &self,
        id: i64,
        is_read: Option<bool>,
        is_starred: Option<bool>,
        is_archived: Option<bool>,
        read_progress: Option<f64>,
    ) -> rusqlite::Result<()> {
        if let Some(v) = is_read {
            self.conn.execute(
                "UPDATE items SET is_read = ?1 WHERE id = ?2",
                params![i64::from(v), id],
            )?;
        }
        if let Some(v) = is_starred {
            self.conn.execute(
                "UPDATE items SET is_starred = ?1 WHERE id = ?2",
                params![i64::from(v), id],
            )?;
        }
        if let Some(v) = is_archived {
            self.conn.execute(
                "UPDATE items SET is_archived = ?1 WHERE id = ?2",
                params![i64::from(v), id],
            )?;
        }
        if let Some(v) = read_progress {
            self.conn.execute(
                "UPDATE items SET read_progress = ?1 WHERE id = ?2",
                params![v.clamp(0.0, 1.0), id],
            )?;
        }
        Ok(())
    }

    pub fn mark_read_scope(
        &self,
        kind: Option<&str>,
        category: Option<&str>,
        source_id: Option<i64>,
        watch_id: Option<i64>,
        older_than_hours: Option<i64>,
    ) -> rusqlite::Result<usize> {
        let mut clauses = vec!["is_read = 0".to_owned(), "is_starred = 0".to_owned()];
        let mut args: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(k) = kind.filter(|v| !v.is_empty()) {
            clauses.push("item_kind = ?".to_owned());
            args.push(k.to_owned().into());
        }
        if let Some(cat) = category.filter(|v| !v.is_empty()) {
            clauses.push("source_id IN (SELECT id FROM sources WHERE category = ?)".to_owned());
            args.push(cat.to_owned().into());
        }
        if let Some(sid) = source_id {
            clauses.push("source_id = ?".to_owned());
            args.push(sid.into());
        }
        if let Some(wid) = watch_id {
            clauses.push("id IN (SELECT item_id FROM item_watches WHERE watch_id = ?)".to_owned());
            args.push(wid.into());
        }
        if let Some(hours) = older_than_hours {
            let cutoff = (Utc::now() - Duration::hours(hours)).to_rfc3339();
            clauses.push("published_at < ?".to_owned());
            args.push(cutoff.into());
        }

        let sql = format!(
            "UPDATE items SET is_read = 1 WHERE {}",
            clauses.join(" AND ")
        );
        self.conn.execute(&sql, rusqlite::params_from_iter(args))
    }

    pub fn expire_old_wire_items(&self) -> rusqlite::Result<usize> {
        let mut total = 0usize;
        let sources = self.list_sources()?;
        for s in sources {
            if s.auto_expire_days > 0 {
                let cutoff = (Utc::now() - Duration::days(s.auto_expire_days)).to_rfc3339();
                total += self.conn.execute(
                    "UPDATE items SET is_read = 1
                     WHERE source_id = ?1 AND is_read = 0 AND is_starred = 0 AND published_at < ?2",
                    params![s.id, cutoff],
                )?;
            }
        }
        Ok(total)
    }

    pub fn list_items(&self, f: &ItemFilter) -> rusqlite::Result<Vec<ItemSummary>> {
        let mut joins = String::from(
            "JOIN sources s ON s.id = i.source_id LEFT JOIN item_scores sc ON sc.item_id = i.id ",
        );
        let mut clauses = vec!["i.is_archived = 0".to_owned()];
        let mut args: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(q) = f.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let fts_q = build_fts_query(q);
            if !fts_q.is_empty() {
                joins.push_str("JOIN items_fts ON items_fts.rowid = i.id ");
                clauses.push("items_fts MATCH ?".to_owned());
                args.push(fts_q.into());
            }
        }

        if let Some(wid) = f.watch_id {
            joins.push_str("JOIN item_watches iw ON iw.item_id = i.id ");
            clauses.push("iw.watch_id = ?".to_owned());
            args.push(wid.into());
        }

        match f.view.as_deref() {
            Some("unread") => clauses.push("i.is_read = 0".to_owned()),
            Some("today") => {
                let cutoff = (Utc::now() - Duration::hours(24)).to_rfc3339();
                clauses.push("i.published_at >= ?".to_owned());
                args.push(cutoff.into());
            }
            Some("starred") => clauses.push("i.is_starred = 1".to_owned()),
            Some("saved") => clauses.push("i.item_kind = 'saved'".to_owned()),
            Some("confirmations") => clauses.push("i.item_kind = 'confirmation'".to_owned()),
            _ => {}
        }

        if f.unread_only == Some(true) {
            clauses.push("i.is_read = 0".to_owned());
        }
        if f.starred_only == Some(true) {
            clauses.push("i.is_starred = 1".to_owned());
        }
        if let Some(k) = f.kind.as_deref().filter(|s| !s.is_empty() && *s != "all") {
            clauses.push("i.item_kind = ?".to_owned());
            args.push(k.to_owned().into());
        }
        if let Some(cat) = f.category.as_deref().filter(|s| !s.is_empty()) {
            clauses.push("s.category = ?".to_owned());
            args.push(cat.to_owned().into());
        }
        if let Some(sid) = f.source_id {
            clauses.push("i.source_id = ?".to_owned());
            args.push(sid.into());
        }

        let order = match f.sort.as_deref() {
            Some("oldest") => "i.published_at ASC, i.id ASC",
            Some("signal") => "COALESCE(sc.signal, -1.0) DESC, i.published_at DESC, i.id DESC",
            _ => "i.published_at DESC, i.id DESC",
        };
        let limit = f.limit.unwrap_or(80).clamp(1, 300);
        let offset = f.offset.unwrap_or(0).max(0);
        args.push(limit.into());
        args.push(offset.into());

        let sql = format!(
            "SELECT i.id, i.source_id, s.title, s.kind, s.category, i.url, i.title, i.author,
                    i.summary, i.image_url, i.media_url, i.published_at, i.reading_mins,
                    i.is_read, i.is_starred, i.is_archived, i.read_progress, i.item_kind,
                    (SELECT COUNT(*) FROM highlights h WHERE h.item_id = i.id),
                    sc.signal, sc.briefing_worthy, sc.topic
             FROM items i
             {joins}
             WHERE {}
             ORDER BY {order}
             LIMIT ? OFFSET ?",
            clauses.join(" AND ")
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let mut items: Vec<ItemSummary> = stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(ItemSummary {
                    id: r.get(0)?,
                    source_id: r.get(1)?,
                    source_title: r.get(2)?,
                    source_kind: r.get(3)?,
                    category: r.get(4)?,
                    url: r.get(5)?,
                    title: r.get(6)?,
                    author: r.get(7)?,
                    summary: r.get(8)?,
                    image_url: r.get(9)?,
                    media_url: r.get(10)?,
                    published_at: r.get(11)?,
                    reading_mins: r.get(12)?,
                    is_read: r.get::<_, i64>(13)? != 0,
                    is_starred: r.get::<_, i64>(14)? != 0,
                    is_archived: r.get::<_, i64>(15)? != 0,
                    read_progress: r.get(16)?,
                    item_kind: r.get(17)?,
                    watches: Vec::new(),
                    highlight_count: r.get(18)?,
                    signal: r.get(19)?,
                    briefing_worthy: r.get(20)?,
                    topic: r.get(21)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        self.attach_watch_badges(&mut items)?;
        Ok(items)
    }

    pub fn get_item(&self, id: i64) -> rusqlite::Result<Option<ItemDetail>> {
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.source_id, s.title, s.kind, s.category, i.url, i.title, i.author,
                    i.summary, i.image_url, i.media_url, i.published_at, i.reading_mins,
                    i.is_read, i.is_starred, i.is_archived, i.read_progress, i.item_kind,
                    i.content_html, i.content_text, i.full_fetched,
                    sc.signal, sc.briefing_worthy, sc.topic
             FROM items i
             JOIN sources s ON s.id = i.source_id
             LEFT JOIN item_scores sc ON sc.item_id = i.id
             WHERE i.id = ?1",
        )?;
        let mut detail = stmt
            .query_row(params![id], |r| {
                Ok(ItemDetail {
                    summary: ItemSummary {
                        id: r.get(0)?,
                        source_id: r.get(1)?,
                        source_title: r.get(2)?,
                        source_kind: r.get(3)?,
                        category: r.get(4)?,
                        url: r.get(5)?,
                        title: r.get(6)?,
                        author: r.get(7)?,
                        summary: r.get(8)?,
                        image_url: r.get(9)?,
                        media_url: r.get(10)?,
                        published_at: r.get(11)?,
                        reading_mins: r.get(12)?,
                        is_read: r.get::<_, i64>(13)? != 0,
                        is_starred: r.get::<_, i64>(14)? != 0,
                        is_archived: r.get::<_, i64>(15)? != 0,
                        read_progress: r.get(16)?,
                        item_kind: r.get(17)?,
                        watches: Vec::new(),
                        highlight_count: 0,
                        signal: r.get(21)?,
                        briefing_worthy: r.get(22)?,
                        topic: r.get(23)?,
                    },
                    content_html: r.get(18)?,
                    content_text: r.get(19)?,
                    full_fetched: r.get::<_, i64>(20)? != 0,
                    highlights: Vec::new(),
                })
            })
            .optional()?;

        if let Some(ref mut d) = detail {
            let mut single = vec![d.summary.clone()];
            self.attach_watch_badges(&mut single)?;
            d.summary = single.remove(0);
            d.highlights = self.list_highlights(Some(id))?;
            d.summary.highlight_count = d.highlights.len() as i64;
        }
        Ok(detail)
    }

    pub fn unscored_recent_items(&self, limit: i64) -> rusqlite::Result<Vec<ScoreCandidate>> {
        let cutoff = (Utc::now() - Duration::hours(48)).to_rfc3339();
        let limit = limit.clamp(1, 200);
        let mut stmt = self.conn.prepare(
            "SELECT i.id, s.title, s.category, i.title, i.summary
             FROM items i
             JOIN sources s ON s.id = i.source_id
             LEFT JOIN item_scores sc ON sc.item_id = i.id
             WHERE i.is_archived = 0
               AND i.published_at >= ?1
               AND i.item_kind NOT IN ('confirmation', 'briefing')
               AND sc.item_id IS NULL
             ORDER BY i.published_at DESC, i.id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cutoff, limit], |r| {
            Ok(ScoreCandidate {
                id: r.get(0)?,
                source_title: r.get(1)?,
                category: r.get(2)?,
                title: r.get(3)?,
                summary: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    pub fn upsert_item_score(&self, item_id: i64, score: &ItemScore) -> rusqlite::Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO item_scores (item_id, signal, briefing_worthy, topic, scored_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(item_id) DO UPDATE SET
               signal = excluded.signal,
               briefing_worthy = excluded.briefing_worthy,
               topic = excluded.topic,
               scored_at = excluded.scored_at",
            params![
                item_id,
                score.signal,
                score.briefing_worthy,
                score.topic,
                now
            ],
        )?;
        Ok(())
    }

    pub fn top_signal_items(&self, limit: i64) -> rusqlite::Result<Vec<ItemSummary>> {
        let cutoff = (Utc::now() - Duration::hours(24)).to_rfc3339();
        let limit = limit.clamp(1, 100);
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.source_id, s.title, s.kind, s.category, i.url, i.title, i.author,
                    i.summary, i.image_url, i.media_url, i.published_at, i.reading_mins,
                    i.is_read, i.is_starred, i.is_archived, i.read_progress, i.item_kind,
                    (SELECT COUNT(*) FROM highlights h WHERE h.item_id = i.id),
                    sc.signal, sc.briefing_worthy, sc.topic
             FROM items i
             JOIN sources s ON s.id = i.source_id
             JOIN item_scores sc ON sc.item_id = i.id
             WHERE i.is_read = 0
               AND i.is_archived = 0
               AND i.published_at >= ?1
               AND i.item_kind NOT IN ('confirmation', 'briefing')
               AND sc.signal IS NOT NULL
             ORDER BY sc.signal DESC, sc.briefing_worthy DESC, i.published_at DESC, i.id DESC
             LIMIT ?2",
        )?;
        let mut items: Vec<ItemSummary> = stmt
            .query_map(params![cutoff, limit], |r| {
                Ok(ItemSummary {
                    id: r.get(0)?,
                    source_id: r.get(1)?,
                    source_title: r.get(2)?,
                    source_kind: r.get(3)?,
                    category: r.get(4)?,
                    url: r.get(5)?,
                    title: r.get(6)?,
                    author: r.get(7)?,
                    summary: r.get(8)?,
                    image_url: r.get(9)?,
                    media_url: r.get(10)?,
                    published_at: r.get(11)?,
                    reading_mins: r.get(12)?,
                    is_read: r.get::<_, i64>(13)? != 0,
                    is_starred: r.get::<_, i64>(14)? != 0,
                    is_archived: r.get::<_, i64>(15)? != 0,
                    read_progress: r.get(16)?,
                    item_kind: r.get(17)?,
                    watches: Vec::new(),
                    highlight_count: r.get(18)?,
                    signal: r.get(19)?,
                    briefing_worthy: r.get(20)?,
                    topic: r.get(21)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        self.attach_watch_badges(&mut items)?;
        Ok(items)
    }

    fn attach_watch_badges(&self, items: &mut [ItemSummary]) -> rusqlite::Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = items.iter().map(|i| i.id.to_string()).collect();
        let sql = format!(
            "SELECT iw.item_id, w.id, w.name, w.color
             FROM item_watches iw
             JOIN watches w ON w.id = iw.watch_id
             WHERE w.enabled = 1 AND iw.item_id IN ({})",
            ids.join(",")
        );
        let mut map: HashMap<i64, Vec<WatchBadge>> = HashMap::new();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                WatchBadge {
                    id: r.get(1)?,
                    name: r.get(2)?,
                    color: r.get(3)?,
                },
            ))
        })?;
        for row in rows {
            let (item_id, badge) = row?;
            map.entry(item_id).or_default().push(badge);
        }
        for item in items.iter_mut() {
            if let Some(badges) = map.remove(&item.id) {
                item.watches = badges;
            }
        }
        Ok(())
    }

    pub fn counts(&self) -> rusqlite::Result<Counts> {
        let cutoff = (Utc::now() - Duration::hours(24)).to_rfc3339();
        let mut c = Counts::default();
        self.conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN published_at >= ?1 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN is_starred = 1 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'saved' AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'newsletter' AND is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'wire' AND is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'feed' AND is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'briefing' AND is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN item_kind = 'confirmation' AND is_read = 0 AND is_archived = 0 THEN 1 ELSE 0 END), 0),
                COUNT(*)
             FROM items",
            params![cutoff],
            |r| {
                c.unread = r.get(0)?;
                c.today = r.get(1)?;
                c.starred = r.get(2)?;
                c.saved = r.get(3)?;
                c.newsletters_unread = r.get(4)?;
                c.wire_unread = r.get(5)?;
                c.feeds_unread = r.get(6)?;
                c.briefings_unread = r.get(7)?;
                c.confirmations = r.get(8)?;
                c.total = r.get(9)?;
                Ok(())
            },
        )?;
        c.highlights = self
            .conn
            .query_row("SELECT COUNT(*) FROM highlights", [], |r| r.get(0))?;
        Ok(c)
    }

    pub fn list_watches(&self) -> rusqlite::Result<Vec<Watch>> {
        let mut stmt = self.conn.prepare(
            "SELECT w.id, w.name, w.terms, w.color, w.enabled,
                    COUNT(iw.item_id) AS hits,
                    COALESCE(SUM(CASE WHEN i.is_read = 0 AND i.is_archived = 0 THEN 1 ELSE 0 END), 0) AS unread_hits
             FROM watches w
             LEFT JOIN item_watches iw ON iw.watch_id = w.id
             LEFT JOIN items i ON i.id = iw.item_id
             GROUP BY w.id
             ORDER BY w.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Watch {
                id: r.get(0)?,
                name: r.get(1)?,
                terms: r.get(2)?,
                color: r.get(3)?,
                enabled: r.get::<_, i64>(4)? != 0,
                hit_count: r.get(5)?,
                unread_hits: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    pub fn upsert_watch(
        &self,
        id: Option<i64>,
        name: &str,
        terms: &str,
        color: &str,
        enabled: bool,
    ) -> rusqlite::Result<i64> {
        let now = Utc::now().to_rfc3339();
        let wid = if let Some(existing_id) = id {
            self.conn.execute(
                "UPDATE watches SET name = ?1, terms = ?2, color = ?3, enabled = ?4 WHERE id = ?5",
                params![name, terms, color, i64::from(enabled), existing_id],
            )?;
            existing_id
        } else {
            self.conn.execute(
                "INSERT INTO watches (name, terms, color, enabled, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(name) DO UPDATE SET terms = excluded.terms, color = excluded.color, enabled = excluded.enabled",
                params![name, terms, color, i64::from(enabled), now],
            )?;
            self.conn.query_row(
                "SELECT id FROM watches WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )?
        };
        self.recompute_watch(wid)?;
        Ok(wid)
    }

    pub fn delete_watch(&self, id: i64) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM watches WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn apply_watches_to_item(
        &self,
        item_id: i64,
        title: &str,
        summary: &str,
        body: &str,
    ) -> rusqlite::Result<()> {
        let watches = self.active_watches()?;
        self.apply_watches_with(item_id, title, summary, body, &watches)
    }

    fn apply_watches_with(
        &self,
        item_id: i64,
        title: &str,
        summary: &str,
        body: &str,
        watches: &[(i64, String)],
    ) -> rusqlite::Result<()> {
        let body_prefix: String = body.chars().take(6000).collect();
        let hay = format!("{title} {summary} {body_prefix}").to_lowercase();
        self.conn.execute(
            "DELETE FROM item_watches WHERE item_id = ?1",
            params![item_id],
        )?;
        for (watch_id, terms) in watches {
            if watch_matches(terms, &hay) {
                self.conn.execute(
                    "INSERT OR IGNORE INTO item_watches (item_id, watch_id) VALUES (?1, ?2)",
                    params![item_id, watch_id],
                )?;
            }
        }
        Ok(())
    }

    pub fn recompute_watch(&self, watch_id: i64) -> rusqlite::Result<usize> {
        let info: Option<(String, bool)> = self
            .conn
            .query_row(
                "SELECT terms, enabled FROM watches WHERE id = ?1",
                params![watch_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()?;
        self.conn.execute(
            "DELETE FROM item_watches WHERE watch_id = ?1",
            params![watch_id],
        )?;
        let Some((terms, enabled)) = info else {
            return Ok(0);
        };
        if !enabled {
            return Ok(0);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, summary, substr(content_text, 1, 6000) FROM items ORDER BY published_at DESC LIMIT 2000")?;
        let rows: Vec<(i64, String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut hits = 0usize;
        for (item_id, title, summary, body) in rows {
            let hay = format!("{title} {summary} {body}").to_lowercase();
            if watch_matches(&terms, &hay) {
                self.conn.execute(
                    "INSERT OR IGNORE INTO item_watches (item_id, watch_id) VALUES (?1, ?2)",
                    params![item_id, watch_id],
                )?;
                hits += 1;
            }
        }
        Ok(hits)
    }

    pub fn add_highlight(&self, item_id: i64, quote: &str, note: &str) -> rusqlite::Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO highlights (item_id, quote, note, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![item_id, quote, note, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_highlight(&self, id: i64) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM highlights WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn list_highlights(&self, item_id: Option<i64>) -> rusqlite::Result<Vec<Highlight>> {
        let (sql, args): (&str, Vec<rusqlite::types::Value>) = if let Some(iid) = item_id {
            (
                "SELECT h.id, h.item_id, i.title, i.url, s.title, h.quote, h.note, h.created_at
                 FROM highlights h
                 JOIN items i ON i.id = h.item_id
                 JOIN sources s ON s.id = i.source_id
                 WHERE h.item_id = ?1
                 ORDER BY h.created_at DESC",
                vec![iid.into()],
            )
        } else {
            (
                "SELECT h.id, h.item_id, i.title, i.url, s.title, h.quote, h.note, h.created_at
                 FROM highlights h
                 JOIN items i ON i.id = h.item_id
                 JOIN sources s ON s.id = i.source_id
                 ORDER BY h.created_at DESC
                 LIMIT 200",
                vec![],
            )
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok(Highlight {
                id: r.get(0)?,
                item_id: r.get(1)?,
                item_title: r.get(2)?,
                item_url: r.get(3)?,
                source_title: r.get(4)?,
                quote: r.get(5)?,
                note: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        rows.collect()
    }

    pub fn set_telemetry(&self, key: &str, payload: &serde_json::Value) -> rusqlite::Result<()> {
        let now = Utc::now().to_rfc3339();
        let text = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_owned());
        self.conn.execute(
            "INSERT INTO telemetry (key, payload, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at",
            params![key, text, now],
        )?;
        Ok(())
    }

    pub fn get_all_telemetry(&self) -> rusqlite::Result<HashMap<String, serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, payload, updated_at FROM telemetry")?;
        let mut out = HashMap::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (k, p, updated_at) = row?;
            let val: serde_json::Value =
                serde_json::from_str(&p).unwrap_or(serde_json::Value::Null);
            out.insert(
                k,
                serde_json::json!({ "data": val, "updated_at": updated_at }),
            );
        }
        Ok(out)
    }

    /// Detect developing multi-source stories in the last 72 hours:
    /// groups articles from >= 2 distinct sources that share salient title tokens.
    pub fn developing_clusters(&self) -> rusqlite::Result<Vec<StoryCluster>> {
        let cutoff = (Utc::now() - Duration::hours(72)).to_rfc3339();
        let items = self.list_items(&ItemFilter {
            limit: Some(250),
            ..Default::default()
        })?;
        let recent: Vec<ItemSummary> = items
            .into_iter()
            .filter(|i| i.published_at >= cutoff && i.item_kind != "confirmation")
            .collect();

        let token_sets: Vec<HashSet<String>> =
            recent.iter().map(|i| salient_tokens(&i.title)).collect();
        let mut freq: HashMap<String, usize> = HashMap::new();
        for set in &token_sets {
            for t in set {
                *freq.entry(t.clone()).or_insert(0) += 1;
            }
        }

        // Seed clusters by high-signal tokens appearing in 2..=18 recent items across >= 2 sources
        let mut used_items: HashSet<i64> = HashSet::new();
        let mut candidates: Vec<(String, Vec<usize>, usize)> = Vec::new();
        for (tok, &cnt) in &freq {
            if !(2..=18).contains(&cnt) || tok.len() < 4 {
                continue;
            }
            let idxs: Vec<usize> = token_sets
                .iter()
                .enumerate()
                .filter(|(_, s)| s.contains(tok))
                .map(|(idx, _)| idx)
                .collect();
            let distinct_sources: HashSet<i64> =
                idxs.iter().map(|&idx| recent[idx].source_id).collect();
            if distinct_sources.len() >= 2 {
                candidates.push((tok.clone(), idxs, distinct_sources.len()));
            }
        }
        candidates.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.len().cmp(&a.1.len())));

        let mut clusters = Vec::new();
        for (tok, idxs, _) in candidates {
            if clusters.len() >= 8 {
                break;
            }
            let fresh: Vec<ItemSummary> = idxs
                .into_iter()
                .map(|i| recent[i].clone())
                .filter(|it| !used_items.contains(&it.id))
                .collect();
            let distinct_sources: HashSet<i64> = fresh.iter().map(|i| i.source_id).collect();
            if distinct_sources.len() < 2 {
                continue;
            }
            for it in &fresh {
                used_items.insert(it.id);
            }
            let lead_title = fresh[0].title.clone();
            let latest_at = fresh[0].published_at.clone();
            clusters.push(StoryCluster {
                topic: capitalize_topic(&tok),
                lead_title,
                source_count: distinct_sources.len(),
                item_count: fresh.len(),
                latest_at,
                items: fresh.into_iter().take(6).collect(),
            });
        }
        Ok(clusters)
    }

    pub fn top_by_category(
        &self,
        per_cat: i64,
    ) -> rusqlite::Result<HashMap<String, Vec<ItemSummary>>> {
        let mut cat_stmt = self.conn.prepare(
            "SELECT DISTINCT category FROM sources
             WHERE enabled = 1 AND url NOT LIKE 'clip://%' AND url NOT LIKE 'briefing://%'
             ORDER BY category COLLATE NOCASE",
        )?;
        let cats: Vec<String> = cat_stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = HashMap::new();
        for cat in cats {
            let items = self.list_items(&ItemFilter {
                category: Some(cat.clone()),
                limit: Some(per_cat),
                ..Default::default()
            })?;
            if !items.is_empty() {
                out.insert(cat, items);
            }
        }
        Ok(out)
    }

    pub fn export_opml(&self) -> rusqlite::Result<String> {
        let sources = self.list_sources()?;
        let mut by_cat: HashMap<String, Vec<Source>> = HashMap::new();
        for s in sources {
            if s.url.starts_with("http://") || s.url.starts_with("https://") {
                by_cat.entry(s.category.clone()).or_default().push(s);
            }
        }
        let mut cats: Vec<String> = by_cat.keys().cloned().collect();
        cats.sort();
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head><title>news.su.is subscriptions</title></head>\n  <body>\n",
        );
        for cat in cats {
            xml.push_str(&format!("    <outline text=\"{}\">\n", xml_escape(&cat)));
            if let Some(list) = by_cat.get(&cat) {
                for s in list {
                    xml.push_str(&format!(
                        "      <outline text=\"{}\" title=\"{}\" type=\"rss\" xmlUrl=\"{}\" htmlUrl=\"{}\" />\n",
                        xml_escape(&s.title),
                        xml_escape(&s.title),
                        xml_escape(&s.url),
                        xml_escape(&s.site_url)
                    ));
                }
            }
            xml.push_str("    </outline>\n");
        }
        xml.push_str("  </body>\n</opml>\n");
        Ok(xml)
    }
}

pub fn hash_guid(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let bytes = h.finalize();
    bytes.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

fn watch_matches(terms: &str, haystack_lower: &str) -> bool {
    for raw in terms.split([',', '\n', ';']) {
        let t = raw.trim().to_lowercase();
        if t.len() < 2 {
            continue;
        }
        if t.len() <= 3 {
            // Short acronyms like "NH" or "AI": require word boundaries
            if contains_word(haystack_lower, &t) {
                return true;
            }
        } else if haystack_lower.contains(&t) {
            return true;
        }
    }
    false
}

fn contains_word(hay: &str, word: &str) -> bool {
    let wb = word.as_bytes();
    let hb = hay.as_bytes();
    let mut i = 0;
    while i + wb.len() <= hb.len() {
        if let Some(pos) = hay[i..].find(word) {
            let start = i + pos;
            let end = start + wb.len();
            let left_ok = start == 0 || !hb[start - 1].is_ascii_alphanumeric();
            let right_ok = end == hb.len() || !hb[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            i = start + 1;
        } else {
            break;
        }
    }
    false
}

fn build_fts_query(raw: &str) -> String {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|w| {
            let cleaned: String = w
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            cleaned
        })
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    tokens.join(" AND ")
}

fn salient_tokens(title: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "thanksgiving",
        "christmas",
        "holiday",
        "weekend",
        "morning",
        "evening",
        "discuss",
        "discussion",
        "server",
        "servers",
        "everyone",
        "differences",
        "planned",
        "national",
        "country",
        "leader",
        "leaders",
        "leadership",
        "company",
        "companies",
        "market",
        "about",
        "after",
        "again",
        "against",
        "almost",
        "already",
        "also",
        "always",
        "another",
        "around",
        "back",
        "because",
        "become",
        "before",
        "behind",
        "being",
        "best",
        "better",
        "between",
        "beyond",
        "bill",
        "both",
        "bring",
        "build",
        "building",
        "built",
        "call",
        "called",
        "calls",
        "case",
        "change",
        "check",
        "city",
        "clear",
        "close",
        "come",
        "comes",
        "coming",
        "could",
        "daily",
        "data",
        "days",
        "dead",
        "deep",
        "does",
        "done",
        "down",
        "drive",
        "during",
        "early",
        "easy",
        "edge",
        "even",
        "ever",
        "every",
        "exit",
        "face",
        "fact",
        "fall",
        "fast",
        "feel",
        "file",
        "find",
        "fine",
        "first",
        "five",
        "force",
        "form",
        "found",
        "four",
        "free",
        "from",
        "full",
        "future",
        "game",
        "gets",
        "getting",
        "give",
        "given",
        "global",
        "goes",
        "going",
        "good",
        "great",
        "group",
        "grow",
        "guide",
        "half",
        "hand",
        "happen",
        "happened",
        "hard",
        "have",
        "head",
        "hear",
        "held",
        "help",
        "here",
        "high",
        "hold",
        "home",
        "hope",
        "hour",
        "hours",
        "house",
        "human",
        "idea",
        "ideas",
        "inside",
        "into",
        "issue",
        "just",
        "keep",
        "kept",
        "kill",
        "kind",
        "know",
        "known",
        "large",
        "last",
        "late",
        "later",
        "latest",
        "launch",
        "lead",
        "learn",
        "least",
        "leave",
        "left",
        "less",
        "letter",
        "life",
        "like",
        "line",
        "list",
        "little",
        "live",
        "lives",
        "local",
        "long",
        "look",
        "looking",
        "looks",
        "lose",
        "lost",
        "love",
        "made",
        "main",
        "major",
        "make",
        "makes",
        "making",
        "many",
        "mark",
        "matter",
        "mean",
        "means",
        "meet",
        "might",
        "mind",
        "miss",
        "modern",
        "money",
        "month",
        "months",
        "more",
        "most",
        "move",
        "moves",
        "much",
        "must",
        "name",
        "near",
        "need",
        "needs",
        "never",
        "news",
        "next",
        "night",
        "note",
        "notes",
        "nothing",
        "number",
        "once",
        "only",
        "open",
        "order",
        "other",
        "others",
        "over",
        "page",
        "paid",
        "paper",
        "part",
        "parts",
        "pass",
        "past",
        "path",
        "people",
        "person",
        "place",
        "plan",
        "plans",
        "play",
        "plus",
        "podcast",
        "point",
        "post",
        "power",
        "press",
        "price",
        "public",
        "push",
        "puts",
        "question",
        "quick",
        "quite",
        "raise",
        "rate",
        "reach",
        "read",
        "reading",
        "ready",
        "real",
        "really",
        "reason",
        "recent",
        "release",
        "releases",
        "report",
        "reports",
        "results",
        "return",
        "review",
        "right",
        "rise",
        "risk",
        "road",
        "role",
        "room",
        "rule",
        "rules",
        "runs",
        "safe",
        "said",
        "same",
        "save",
        "says",
        "scale",
        "second",
        "seen",
        "self",
        "sell",
        "send",
        "sense",
        "series",
        "serve",
        "service",
        "sets",
        "seven",
        "share",
        "shift",
        "short",
        "should",
        "show",
        "shows",
        "side",
        "sign",
        "simple",
        "since",
        "single",
        "site",
        "size",
        "small",
        "smart",
        "some",
        "something",
        "soon",
        "sort",
        "sound",
        "source",
        "space",
        "speak",
        "special",
        "spend",
        "staff",
        "stage",
        "stand",
        "start",
        "started",
        "state",
        "states",
        "stay",
        "step",
        "steps",
        "still",
        "stop",
        "story",
        "strong",
        "study",
        "stuff",
        "such",
        "sunday",
        "sure",
        "system",
        "systems",
        "take",
        "taken",
        "takes",
        "taking",
        "talk",
        "talks",
        "team",
        "tell",
        "term",
        "terms",
        "test",
        "than",
        "that",
        "their",
        "them",
        "then",
        "there",
        "these",
        "they",
        "thing",
        "things",
        "think",
        "thinking",
        "third",
        "this",
        "those",
        "though",
        "thought",
        "three",
        "through",
        "time",
        "times",
        "today",
        "together",
        "told",
        "took",
        "tools",
        "total",
        "toward",
        "town",
        "track",
        "trade",
        "tried",
        "true",
        "trust",
        "trying",
        "turn",
        "turns",
        "twice",
        "type",
        "under",
        "unit",
        "until",
        "update",
        "updates",
        "used",
        "user",
        "users",
        "using",
        "value",
        "very",
        "video",
        "view",
        "views",
        "visit",
        "voice",
        "vote",
        "wait",
        "walk",
        "want",
        "wants",
        "warn",
        "watch",
        "water",
        "ways",
        "week",
        "weekly",
        "weeks",
        "well",
        "went",
        "were",
        "what",
        "when",
        "where",
        "whether",
        "which",
        "while",
        "white",
        "whole",
        "whose",
        "wide",
        "will",
        "wins",
        "with",
        "within",
        "without",
        "woman",
        "women",
        "word",
        "words",
        "work",
        "workers",
        "working",
        "works",
        "world",
        "worth",
        "would",
        "write",
        "wrong",
        "wrote",
        "year",
        "years",
        "young",
        "your",
    ];
    let mut set = HashSet::new();
    for raw in title.split(|c: char| !c.is_alphanumeric() && c != '-') {
        let trimmed = raw.trim_matches('-');
        let tok = trimmed.to_lowercase();
        let is_proper = trimmed
            .chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false);
        let min_len = if is_proper { 4 } else { 5 };
        if tok.len() >= min_len
            && !tok.chars().all(|c| c.is_ascii_digit())
            && !STOP.contains(&tok.as_str())
        {
            set.insert(tok);
        }
    }
    set
}

fn capitalize_topic(tok: &str) -> String {
    if tok.len() <= 4 && ["tsmc", "asml", "nato", "cisa", "nvda", "qubes", "risc"].contains(&tok) {
        return tok.to_uppercase();
    }
    let mut chars = tok.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_fts_watch_and_clustering() {
        let dir = std::env::temp_dir().join(format!("news-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::init(&dir.join("news.db")).expect("open store");
        let sources = store.list_sources().expect("sources");
        assert!(sources.len() >= 20, "starter sources seeded");

        let s1 = sources[0].id;
        let s2 = sources[1].id;
        let now = Utc::now().to_rfc3339();
        let (id1, inserted1) = store
            .upsert_item(&NewItem {
                source_id: s1,
                guid: "g1".into(),
                url: "https://example.com/1".into(),
                title: "TSMC Arizona Fab Reaches Volume Production".into(),
                author: "Analyst".into(),
                summary: "Semiconductor supply chain milestone".into(),
                content_html: "<p>TSMC wafer yield details</p>".into(),
                content_text: "TSMC wafer yield details".into(),
                image_url: String::new(),
                media_url: String::new(),
                published_at: now.clone(),
                reading_mins: 4,
                item_kind: "newsletter".into(),
            })
            .expect("insert 1");
        assert!(inserted1);
        assert!(id1 > 0);

        store
            .upsert_item(&NewItem {
                source_id: s2,
                guid: "g2".into(),
                url: "https://example.com/2".into(),
                title: "Why TSMC Arizona Yields Surprised Competitors".into(),
                author: "Writer".into(),
                summary: "Deep dive on Arizona fab".into(),
                content_html: "<p>Arizona fab report</p>".into(),
                content_text: "Arizona fab report".into(),
                image_url: String::new(),
                media_url: String::new(),
                published_at: now,
                reading_mins: 6,
                item_kind: "newsletter".into(),
            })
            .expect("insert 2");

        // FTS5 search
        let hits = store
            .list_items(&ItemFilter {
                q: Some("Arizona".into()),
                ..Default::default()
            })
            .expect("fts search");
        assert_eq!(hits.len(), 2);
        assert!(!hits[0].watches.is_empty(), "watch should auto-match TSMC");

        // Multi-source cluster detection
        let clusters = store.developing_clusters().expect("clusters");
        assert!(
            !clusters.is_empty(),
            "two distinct sources on TSMC should cluster"
        );

        // OPML export
        let opml = store.export_opml().expect("opml");
        assert!(opml.contains("<opml version=\"2.0\">"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn item_scores_filtering_sorting_and_top_signal() {
        let dir = std::env::temp_dir().join(format!("news-scores-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::init(&dir.join("news.db")).expect("open store");
        let sid = store.list_sources().expect("sources")[0].id;
        let now = Utc::now();
        let recent = now.to_rfc3339();
        let old = (now - Duration::hours(72)).to_rfc3339();

        let mk = |guid: &str, title: &str, published_at: &str, kind: &str| NewItem {
            source_id: sid,
            guid: guid.into(),
            url: format!("https://example.com/{guid}"),
            title: title.into(),
            author: String::new(),
            summary: format!("Summary for {title}"),
            content_html: String::new(),
            content_text: String::new(),
            image_url: String::new(),
            media_url: String::new(),
            published_at: published_at.into(),
            reading_mins: 2,
            item_kind: kind.into(),
        };

        let (id_low, _) = store
            .upsert_item(&mk("low", "Routine PR piece", &recent, "wire"))
            .unwrap();
        let (id_high, _) = store
            .upsert_item(&mk(
                "high",
                "Major Chip Breakthrough",
                &recent,
                "newsletter",
            ))
            .unwrap();
        let (id_unscored, _) = store
            .upsert_item(&mk("unscored", "Brand new unscored", &recent, "feed"))
            .unwrap();
        let (_id_confirm, _) = store
            .upsert_item(&mk("conf", "Confirm subscription", &recent, "confirmation"))
            .unwrap();
        let (_id_brief, _) = store
            .upsert_item(&mk("brief", "Morning Briefing", &recent, "briefing"))
            .unwrap();
        let (_id_old, _) = store
            .upsert_item(&mk("old", "Three days ago", &old, "wire"))
            .unwrap();

        // unscored_recent_items skips confirmation, briefing, and >48h items
        let candidates = store.unscored_recent_items(25).unwrap();
        let cids: Vec<i64> = candidates.iter().map(|c| c.id).collect();
        assert_eq!(cids.len(), 3);
        assert!(cids.contains(&id_low));
        assert!(cids.contains(&id_high));
        assert!(cids.contains(&id_unscored));

        store
            .upsert_item_score(
                id_low,
                &ItemScore {
                    signal: 0.45,
                    briefing_worthy: 0.12,
                    topic: "culture_other".into(),
                },
            )
            .unwrap();
        store
            .upsert_item_score(
                id_high,
                &ItemScore {
                    signal: 2.85,
                    briefing_worthy: 0.94,
                    topic: "ai_tech".into(),
                },
            )
            .unwrap();

        // Already-scored items no longer appear in unscored_recent_items
        let remaining = store.unscored_recent_items(25).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, id_unscored);

        // sort=signal puts highest signal first and unscored last
        let sorted = store
            .list_items(&ItemFilter {
                sort: Some("signal".into()),
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sorted[0].id, id_high);
        assert_eq!(sorted[0].topic.as_deref(), Some("ai_tech"));
        assert!((sorted[0].signal.unwrap() - 2.85).abs() < 1e-9);
        assert_eq!(sorted[1].id, id_low);
        assert!(sorted[2].signal.is_none());

        // get_item returns attached score
        let detail = store.get_item(id_high).unwrap().unwrap();
        assert_eq!(detail.summary.topic.as_deref(), Some("ai_tech"));

        // top_signal_items returns unread, last-24h scored items ordered by signal DESC
        let top = store.top_signal_items(15).unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].id, id_high);
        assert_eq!(top[1].id, id_low);

        // Marking high-signal item read removes it from top_signal_items
        store
            .update_item_state(id_high, Some(true), None, None, None)
            .unwrap();
        let top_after = store.top_signal_items(15).unwrap();
        assert_eq!(top_after.len(), 1);
        assert_eq!(top_after[0].id, id_low);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
