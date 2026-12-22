//! SQLite storage for tracks, courses, study items, drafts, run history,
//! Socratic skill maps, and live workspace state, with disk mirroring of
//! editable code files under `<state>/workspaces/`.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fsrs::{self, MemoryState, Rating, RatingPreview};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub subtitle: String,
    pub goal_text: String,
    pub target_date: String,
    pub base_done: i64,
    pub progress_total: i64,
    pub progress_unit: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Course {
    pub id: i64,
    pub track_id: i64,
    pub code: String,
    pub title: String,
    pub kind: String,
    pub credits: i64,
    pub status: String,
    pub sort_order: i64,
    pub summary: String,
    pub notes_md: String,
    pub target_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemFile {
    pub name: String,
    pub editable: bool,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestCaseSpec {
    pub name: String,
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub expected: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RubricCriterion {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudyItem {
    pub id: i64,
    pub course_id: i64,
    pub slug: String,
    pub num: String,
    pub short_label: String,
    pub title: String,
    pub kind: String,
    pub language: String,
    pub skill: String,
    pub prompt_md: String,
    pub main_class: String,
    pub files: Vec<ItemFile>,
    pub tests: Vec<TestCaseSpec>,
    pub rubric: Vec<RubricCriterion>,
    pub meta: Value,
    pub sort_order: i64,
    pub passed: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: i64,
    pub item_id: i64,
    pub mode: String,
    pub ok: bool,
    pub duration_ms: i64,
    pub summary: String,
    pub output: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamBlock {
    pub id: String,
    pub course_id: Option<i64>,
    pub seq: i64,
    pub kind: String,
    pub title: String,
    pub body_md: String,
    pub payload: Value,
    pub response: Value,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillEntry {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub level: i64,
    pub note: String,
    pub sort_order: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertItemInput {
    pub track_slug: Option<String>,
    pub course_code: String,
    pub slug: String,
    pub num: Option<String>,
    pub short_label: Option<String>,
    pub title: String,
    pub kind: String,
    pub language: Option<String>,
    pub skill: Option<String>,
    pub prompt_md: String,
    pub main_class: Option<String>,
    pub files: Option<Vec<ItemFile>>,
    pub tests: Option<Vec<TestCaseSpec>>,
    pub rubric: Option<Vec<RubricCriterion>>,
    pub meta: Option<Value>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertCardInput {
    pub course_code: String,
    pub slug: Option<String>,
    pub skill: Option<String>,
    pub card_kind: Option<String>,
    pub front_md: String,
    pub back_md: String,
    pub hint_md: Option<String>,
    pub tags: Option<Vec<String>>,
    pub source_item_slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardView {
    pub id: i64,
    pub course_id: i64,
    pub course_code: String,
    pub slug: String,
    pub skill: String,
    pub card_kind: String,
    pub front_md: String,
    pub back_md: String,
    pub hint_md: String,
    pub tags: Vec<String>,
    pub source_item_slug: String,
    pub suspended: bool,
    pub state: String,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: i64,
    pub lapses: i64,
    pub due_at: String,
    pub last_review_at: Option<String>,
    pub retrievability: Option<f64>,
    pub is_due: bool,
    pub is_leech: bool,
    pub previews: Vec<RatingPreview>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewResult {
    pub review_id: i64,
    pub card: CardView,
    pub interval_label: String,
    pub scheduled_days: f64,
}

pub struct Store {
    conn: Connection,
    workspaces_dir: PathBuf,
}

impl Store {
    /// One-time startup initialization: creates directories, enables WAL, and
    /// runs schema migrations.
    pub fn init(state_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(state_dir).map_err(|e| format!("create state dir: {e}"))?;
        let workspaces_dir = state_dir.join("workspaces");
        std::fs::create_dir_all(&workspaces_dir)
            .map_err(|e| format!("create workspaces dir: {e}"))?;
        let db_path = state_dir.join("learn.sqlite");
        let conn = Connection::open(&db_path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| format!("busy_timeout: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(|e| format!("pragma: {e}"))?;
        let store = Self {
            conn,
            workspaces_dir,
        };
        store.migrate()?;
        Ok(store)
    }

    /// Lightweight per-request open (assumes `Store::init` already ran).
    pub fn open(state_dir: &Path) -> Result<Self, String> {
        let workspaces_dir = state_dir.join("workspaces");
        let db_path = state_dir.join("learn.sqlite");
        let conn = Connection::open(&db_path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| format!("busy_timeout: {e}"))?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(|e| format!("pragma: {e}"))?;
        Ok(Self {
            conn,
            workspaces_dir,
        })
    }

    fn migrate(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS tracks (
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
                CREATE TABLE IF NOT EXISTS courses (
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
                    target_date TEXT NOT NULL DEFAULT '',
                    UNIQUE(track_id, code)
                );
                CREATE TABLE IF NOT EXISTS items (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    course_id INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
                    slug TEXT NOT NULL,
                    num TEXT NOT NULL DEFAULT '',
                    short_label TEXT NOT NULL DEFAULT '',
                    title TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'code',
                    language TEXT NOT NULL DEFAULT 'java',
                    skill TEXT NOT NULL DEFAULT '',
                    prompt_md TEXT NOT NULL DEFAULT '',
                    main_class TEXT NOT NULL DEFAULT '',
                    files_json TEXT NOT NULL DEFAULT '[]',
                    tests_json TEXT NOT NULL DEFAULT '[]',
                    rubric_json TEXT NOT NULL DEFAULT '[]',
                    meta_json TEXT NOT NULL DEFAULT '{}',
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    passed INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    UNIQUE(course_id, slug)
                );
                CREATE TABLE IF NOT EXISTS drafts (
                    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                    filename TEXT NOT NULL,
                    content TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY(item_id, filename)
                );
                CREATE TABLE IF NOT EXISTS runs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                    mode TEXT NOT NULL,
                    ok INTEGER NOT NULL,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    summary TEXT NOT NULL DEFAULT '',
                    output_json TEXT NOT NULL DEFAULT '{}',
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_runs_item_id ON runs(item_id, id DESC);
                CREATE TABLE IF NOT EXISTS skills (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    course_id INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
                    name TEXT NOT NULL,
                    level INTEGER NOT NULL DEFAULT 0,
                    note TEXT NOT NULL DEFAULT '',
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    UNIQUE(course_id, name)
                );
                CREATE TABLE IF NOT EXISTS kv (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS cards (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    course_id INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
                    slug TEXT NOT NULL,
                    skill TEXT NOT NULL DEFAULT '',
                    card_kind TEXT NOT NULL DEFAULT 'recall',
                    front_md TEXT NOT NULL,
                    back_md TEXT NOT NULL,
                    hint_md TEXT NOT NULL DEFAULT '',
                    tags_json TEXT NOT NULL DEFAULT '[]',
                    source_item_slug TEXT NOT NULL DEFAULT '',
                    suspended INTEGER NOT NULL DEFAULT 0,
                    state TEXT NOT NULL DEFAULT 'new',
                    stability REAL NOT NULL DEFAULT 0.0,
                    difficulty REAL NOT NULL DEFAULT 0.0,
                    reps INTEGER NOT NULL DEFAULT 0,
                    lapses INTEGER NOT NULL DEFAULT 0,
                    due_at TEXT NOT NULL,
                    last_review_at TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    UNIQUE(course_id, slug)
                );
                CREATE INDEX IF NOT EXISTS idx_cards_course_due
                    ON cards(course_id, suspended, due_at);
                CREATE TABLE IF NOT EXISTS card_reviews (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    card_id INTEGER NOT NULL REFERENCES cards(id) ON DELETE CASCADE,
                    rating INTEGER NOT NULL,
                    elapsed_days REAL NOT NULL DEFAULT 0.0,
                    scheduled_days REAL NOT NULL DEFAULT 0.0,
                    response_ms INTEGER NOT NULL DEFAULT 0,
                    user_answer TEXT NOT NULL DEFAULT '',
                    prev_state TEXT NOT NULL,
                    prev_stability REAL NOT NULL,
                    prev_difficulty REAL NOT NULL,
                    prev_reps INTEGER NOT NULL,
                    prev_lapses INTEGER NOT NULL,
                    prev_due_at TEXT NOT NULL,
                    prev_last_review_at TEXT,
                    reviewed_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_card_reviews_card
                    ON card_reviews(card_id, id DESC);
                CREATE INDEX IF NOT EXISTS idx_card_reviews_time
                    ON card_reviews(reviewed_at DESC);
                CREATE TABLE IF NOT EXISTS workspace_events (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    kind TEXT NOT NULL,
                    summary TEXT NOT NULL,
                    payload_json TEXT NOT NULL DEFAULT '{}',
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_workspace_events_id
                    ON workspace_events(id DESC);
                CREATE TABLE IF NOT EXISTS stream_blocks (
                    id TEXT PRIMARY KEY,
                    course_id INTEGER,
                    seq INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    body_md TEXT NOT NULL DEFAULT '',
                    payload_json TEXT NOT NULL DEFAULT '{}',
                    response_json TEXT NOT NULL DEFAULT '{}',
                    status TEXT NOT NULL DEFAULT 'active',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_stream_blocks_course_seq
                    ON stream_blocks(course_id, seq ASC);",
            )
            .map_err(|e| format!("migrate: {e}"))?;

        let mut stmt = self
            .conn
            .prepare("PRAGMA table_info(courses)")
            .map_err(|e| format!("pragma courses: {e}"))?;
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| format!("query pragma courses: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect pragma courses: {e}"))?;
        if !cols.iter().any(|c| c == "target_date") {
            self.conn
                .execute(
                    "ALTER TABLE courses ADD COLUMN target_date TEXT NOT NULL DEFAULT ''",
                    [],
                )
                .map_err(|e| format!("alter courses add target_date: {e}"))?;
        }
        Ok(())
    }

    pub fn is_empty(&self) -> Result<bool, String> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .map_err(|e| format!("count tracks: {e}"))?;
        Ok(count == 0)
    }

    pub fn get_kv(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(|e| format!("get_kv {key}: {e}"))
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO kv(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|e| format!("set_kv {key}: {e}"))?;
        Ok(())
    }

    pub fn list_tracks(&self) -> Result<Vec<Track>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, slug, title, subtitle, goal_text, target_date,
                        base_done, progress_total, progress_unit, sort_order
                 FROM tracks ORDER BY sort_order ASC, id ASC",
            )
            .map_err(|e| format!("prepare tracks: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Track {
                    id: r.get(0)?,
                    slug: r.get(1)?,
                    title: r.get(2)?,
                    subtitle: r.get(3)?,
                    goal_text: r.get(4)?,
                    target_date: r.get(5)?,
                    base_done: r.get(6)?,
                    progress_total: r.get(7)?,
                    progress_unit: r.get(8)?,
                    sort_order: r.get(9)?,
                })
            })
            .map_err(|e| format!("query tracks: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect tracks: {e}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_track(
        &self,
        slug: &str,
        title: &str,
        subtitle: &str,
        goal_text: &str,
        target_date: &str,
        base_done: i64,
        progress_total: i64,
        progress_unit: &str,
        sort_order: i64,
    ) -> Result<Track, String> {
        let now = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO tracks(slug, title, subtitle, goal_text, target_date, base_done, progress_total, progress_unit, sort_order, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(slug) DO UPDATE SET
                    title = excluded.title,
                    subtitle = excluded.subtitle,
                    goal_text = excluded.goal_text,
                    target_date = excluded.target_date,
                    base_done = excluded.base_done,
                    progress_total = excluded.progress_total,
                    progress_unit = excluded.progress_unit,
                    sort_order = excluded.sort_order",
                params![
                    slug,
                    title,
                    subtitle,
                    goal_text,
                    target_date,
                    base_done,
                    progress_total,
                    progress_unit,
                    sort_order,
                    now
                ],
            )
            .map_err(|e| format!("upsert_track: {e}"))?;
        self.get_track_by_slug(slug)?
            .ok_or_else(|| format!("track missing after upsert: {slug}"))
    }

    pub fn get_track_by_slug(&self, slug: &str) -> Result<Option<Track>, String> {
        self.conn
            .query_row(
                "SELECT id, slug, title, subtitle, goal_text, target_date,
                        base_done, progress_total, progress_unit, sort_order
                 FROM tracks WHERE slug = ?1",
                [slug],
                |r| {
                    Ok(Track {
                        id: r.get(0)?,
                        slug: r.get(1)?,
                        title: r.get(2)?,
                        subtitle: r.get(3)?,
                        goal_text: r.get(4)?,
                        target_date: r.get(5)?,
                        base_done: r.get(6)?,
                        progress_total: r.get(7)?,
                        progress_unit: r.get(8)?,
                        sort_order: r.get(9)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("get_track_by_slug: {e}"))
    }

    pub fn list_courses(&self, track_id: i64) -> Result<Vec<Course>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, track_id, code, title, kind, credits, status, sort_order, summary, notes_md, target_date
                 FROM courses WHERE track_id = ?1 ORDER BY sort_order ASC, id ASC",
            )
            .map_err(|e| format!("prepare courses: {e}"))?;
        let rows = stmt
            .query_map([track_id], |r| {
                Ok(Course {
                    id: r.get(0)?,
                    track_id: r.get(1)?,
                    code: r.get(2)?,
                    title: r.get(3)?,
                    kind: r.get(4)?,
                    credits: r.get(5)?,
                    status: r.get(6)?,
                    sort_order: r.get(7)?,
                    summary: r.get(8)?,
                    notes_md: r.get(9)?,
                    target_date: r.get(10)?,
                })
            })
            .map_err(|e| format!("query courses: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect courses: {e}"))
    }

    pub fn get_course_by_code(&self, code: &str) -> Result<Option<Course>, String> {
        self.conn
            .query_row(
                "SELECT id, track_id, code, title, kind, credits, status, sort_order, summary, notes_md, target_date
                 FROM courses WHERE lower(code) = lower(?1) LIMIT 1",
                [code],
                |r| {
                    Ok(Course {
                        id: r.get(0)?,
                        track_id: r.get(1)?,
                        code: r.get(2)?,
                        title: r.get(3)?,
                        kind: r.get(4)?,
                        credits: r.get(5)?,
                        status: r.get(6)?,
                        sort_order: r.get(7)?,
                        summary: r.get(8)?,
                        notes_md: r.get(9)?,
                        target_date: r.get(10)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("get_course_by_code: {e}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_course(
        &self,
        track_id: i64,
        code: &str,
        title: &str,
        kind: &str,
        credits: i64,
        status: &str,
        sort_order: i64,
        summary: &str,
        notes_md: &str,
        target_date: &str,
    ) -> Result<Course, String> {
        let clean_target = validate_target_date(target_date)?;
        self.conn
            .execute(
                "INSERT INTO courses(track_id, code, title, kind, credits, status, sort_order, summary, notes_md, target_date)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(track_id, code) DO UPDATE SET
                    title = excluded.title,
                    kind = excluded.kind,
                    credits = excluded.credits,
                    status = excluded.status,
                    sort_order = excluded.sort_order,
                    summary = excluded.summary,
                    notes_md = CASE WHEN excluded.notes_md != '' THEN excluded.notes_md ELSE courses.notes_md END,
                    target_date = CASE WHEN excluded.target_date != '' THEN excluded.target_date ELSE courses.target_date END",
                params![track_id, code, title, kind, credits, status, sort_order, summary, notes_md, clean_target],
            )
            .map_err(|e| format!("upsert_course: {e}"))?;
        self.conn
            .query_row(
                "SELECT id, track_id, code, title, kind, credits, status, sort_order, summary, notes_md, target_date
                 FROM courses WHERE track_id = ?1 AND code = ?2",
                params![track_id, code],
                |r| {
                    Ok(Course {
                        id: r.get(0)?,
                        track_id: r.get(1)?,
                        code: r.get(2)?,
                        title: r.get(3)?,
                        kind: r.get(4)?,
                        credits: r.get(5)?,
                        status: r.get(6)?,
                        sort_order: r.get(7)?,
                        summary: r.get(8)?,
                        notes_md: r.get(9)?,
                        target_date: r.get(10)?,
                    })
                },
            )
            .map_err(|e| format!("select course: {e}"))
    }

    pub fn set_course_target_date(&self, code: &str, target_date: &str) -> Result<Course, String> {
        let clean = validate_target_date(target_date)?;
        let changed = self
            .conn
            .execute(
                "UPDATE courses SET target_date = ?1 WHERE lower(code) = lower(?2)",
                params![clean, code],
            )
            .map_err(|e| format!("set_course_target_date: {e}"))?;
        if changed == 0 {
            return Err(format!("course not found: {code}"));
        }
        self.get_course_by_code(code)?
            .ok_or_else(|| format!("course missing: {code}"))
    }

    pub fn set_course_status(&self, code: &str, status: &str) -> Result<Course, String> {
        let valid = matches!(status, "active" | "queued" | "completed");
        if !valid {
            return Err(format!(
                "invalid status '{status}' (expected active|queued|completed)"
            ));
        }
        let changed = self
            .conn
            .execute(
                "UPDATE courses SET status = ?1 WHERE lower(code) = lower(?2)",
                params![status, code],
            )
            .map_err(|e| format!("set_course_status: {e}"))?;
        if changed == 0 {
            return Err(format!("course not found: {code}"));
        }
        self.get_course_by_code(code)?
            .ok_or_else(|| format!("course missing: {code}"))
    }

    fn row_to_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<StudyItem> {
        let files_raw: String = r.get(11)?;
        let tests_raw: String = r.get(12)?;
        let rubric_raw: String = r.get(13)?;
        let meta_raw: String = r.get(14)?;
        Ok(StudyItem {
            id: r.get(0)?,
            course_id: r.get(1)?,
            slug: r.get(2)?,
            num: r.get(3)?,
            short_label: r.get(4)?,
            title: r.get(5)?,
            kind: r.get(6)?,
            language: r.get(7)?,
            skill: r.get(8)?,
            prompt_md: r.get(9)?,
            main_class: r.get(10)?,
            files: serde_json::from_str(&files_raw).unwrap_or_default(),
            tests: serde_json::from_str(&tests_raw).unwrap_or_default(),
            rubric: serde_json::from_str(&rubric_raw).unwrap_or_default(),
            meta: serde_json::from_str(&meta_raw).unwrap_or_else(|_| json!({})),
            sort_order: r.get(15)?,
            passed: r.get::<_, i64>(16)? != 0,
            updated_at: r.get(17)?,
        })
    }

    pub fn list_items(&self, course_id: i64) -> Result<Vec<StudyItem>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, course_id, slug, num, short_label, title, kind, language, skill,
                        prompt_md, main_class, files_json, tests_json, rubric_json, meta_json,
                        sort_order, passed, updated_at
                 FROM items WHERE course_id = ?1 ORDER BY sort_order ASC, id ASC",
            )
            .map_err(|e| format!("prepare items: {e}"))?;
        let rows = stmt
            .query_map([course_id], Self::row_to_item)
            .map_err(|e| format!("query items: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect items: {e}"))
    }

    pub fn get_item(&self, item_id: i64) -> Result<Option<StudyItem>, String> {
        self.conn
            .query_row(
                "SELECT id, course_id, slug, num, short_label, title, kind, language, skill,
                        prompt_md, main_class, files_json, tests_json, rubric_json, meta_json,
                        sort_order, passed, updated_at
                 FROM items WHERE id = ?1",
                [item_id],
                Self::row_to_item,
            )
            .optional()
            .map_err(|e| format!("get_item: {e}"))
    }

    pub fn get_item_by_slug(
        &self,
        course_id: i64,
        slug: &str,
    ) -> Result<Option<StudyItem>, String> {
        self.conn
            .query_row(
                "SELECT id, course_id, slug, num, short_label, title, kind, language, skill,
                        prompt_md, main_class, files_json, tests_json, rubric_json, meta_json,
                        sort_order, passed, updated_at
                 FROM items WHERE course_id = ?1 AND lower(slug) = lower(?2)",
                params![course_id, slug],
                Self::row_to_item,
            )
            .optional()
            .map_err(|e| format!("get_item_by_slug: {e}"))
    }

    pub fn upsert_item(&self, input: &UpsertItemInput) -> Result<StudyItem, String> {
        let course = match self.get_course_by_code(&input.course_code)? {
            Some(c) => c,
            None => {
                let track_slug = input.track_slug.as_deref().unwrap_or("wgu-bscs");
                let track = match self.get_track_by_slug(track_slug)? {
                    Some(t) => t,
                    None => {
                        self.upsert_track(track_slug, track_slug, "", "", "", 0, 0, "items", 100)?
                    }
                };
                self.upsert_course(
                    track.id,
                    &input.course_code,
                    &input.course_code,
                    "general",
                    0,
                    "active",
                    100,
                    "",
                    "",
                    "",
                )?
            }
        };
        let now = Utc::now().to_rfc3339();
        let files_json = serde_json::to_string(&input.files.clone().unwrap_or_default())
            .unwrap_or_else(|_| "[]".into());
        let tests_json = serde_json::to_string(&input.tests.clone().unwrap_or_default())
            .unwrap_or_else(|_| "[]".into());
        let rubric_json = serde_json::to_string(&input.rubric.clone().unwrap_or_default())
            .unwrap_or_else(|_| "[]".into());
        let meta_json = serde_json::to_string(&input.meta.clone().unwrap_or_else(|| json!({})))
            .unwrap_or_else(|_| "{}".into());
        let num = input.num.clone().unwrap_or_default();
        let short_label = input
            .short_label
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| input.slug.clone());
        let language = input
            .language
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "java".into());
        let skill = input.skill.clone().unwrap_or_default();
        let main_class = input.main_class.clone().unwrap_or_default();
        let sort_order = input.sort_order.unwrap_or(50);

        self.conn
            .execute(
                "INSERT INTO items(course_id, slug, num, short_label, title, kind, language, skill,
                                   prompt_md, main_class, files_json, tests_json, rubric_json,
                                   meta_json, sort_order, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(course_id, slug) DO UPDATE SET
                    num = excluded.num,
                    short_label = excluded.short_label,
                    title = excluded.title,
                    kind = excluded.kind,
                    language = excluded.language,
                    skill = excluded.skill,
                    prompt_md = excluded.prompt_md,
                    main_class = excluded.main_class,
                    files_json = excluded.files_json,
                    tests_json = excluded.tests_json,
                    rubric_json = excluded.rubric_json,
                    meta_json = excluded.meta_json,
                    sort_order = excluded.sort_order,
                    updated_at = excluded.updated_at",
                params![
                    course.id,
                    input.slug,
                    num,
                    short_label,
                    input.title,
                    input.kind,
                    language,
                    skill,
                    input.prompt_md,
                    main_class,
                    files_json,
                    tests_json,
                    rubric_json,
                    meta_json,
                    sort_order,
                    now
                ],
            )
            .map_err(|e| format!("upsert_item: {e}"))?;
        self.get_item_by_slug(course.id, &input.slug)?
            .ok_or_else(|| format!("item missing after upsert: {}", input.slug))
    }

    pub fn set_item_passed(&self, item_id: i64, passed: bool) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "UPDATE items SET passed = ?1, updated_at = ?2 WHERE id = ?3",
                params![if passed { 1 } else { 0 }, now, item_id],
            )
            .map_err(|e| format!("set_item_passed: {e}"))?;
        Ok(())
    }

    pub fn update_item_rubric(
        &self,
        item_id: i64,
        rubric: &[RubricCriterion],
    ) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        let raw = serde_json::to_string(rubric).map_err(|e| format!("serialize rubric: {e}"))?;
        let all_done = !rubric.is_empty() && rubric.iter().all(|c| c.done);
        self.conn
            .execute(
                "UPDATE items SET rubric_json = ?1, passed = ?2, updated_at = ?3 WHERE id = ?4",
                params![raw, if all_done { 1 } else { 0 }, now, item_id],
            )
            .map_err(|e| format!("update_item_rubric: {e}"))?;
        Ok(())
    }

    pub fn get_drafts(&self, item_id: i64) -> Result<BTreeMap<String, String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT filename, content FROM drafts WHERE item_id = ?1")
            .map_err(|e| format!("prepare drafts: {e}"))?;
        let rows = stmt
            .query_map([item_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| format!("query drafts: {e}"))?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (k, v) = row.map_err(|e| format!("row draft: {e}"))?;
            out.insert(k, v);
        }
        Ok(out)
    }

    pub fn save_draft(&self, item_id: i64, filename: &str, content: &str) -> Result<(), String> {
        let safe_name = sanitize_filename(filename)?;
        let now = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO drafts(item_id, filename, content, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(item_id, filename) DO UPDATE SET
                    content = excluded.content,
                    updated_at = excluded.updated_at",
                params![item_id, safe_name, content, now],
            )
            .map_err(|e| format!("save_draft: {e}"))?;
        self.mirror_item_files_to_disk(item_id)?;
        Ok(())
    }

    pub fn reset_draft(&self, item_id: i64, filename: &str) -> Result<(), String> {
        let safe_name = sanitize_filename(filename)?;
        self.conn
            .execute(
                "DELETE FROM drafts WHERE item_id = ?1 AND filename = ?2",
                params![item_id, safe_name],
            )
            .map_err(|e| format!("reset_draft: {e}"))?;
        self.mirror_item_files_to_disk(item_id)?;
        Ok(())
    }

    pub fn merged_files(&self, item: &StudyItem) -> Result<BTreeMap<String, String>, String> {
        let drafts = self.get_drafts(item.id)?;
        let mut out = BTreeMap::new();
        for f in &item.files {
            if f.editable
                && let Some(d) = drafts.get(&f.name)
            {
                out.insert(f.name.clone(), d.clone());
            } else {
                out.insert(f.name.clone(), f.content.clone());
            }
        }
        // Include scratch/quiz answers saved under extra filenames (e.g. answer.md).
        for (k, v) in drafts {
            out.entry(k).or_insert(v);
        }
        Ok(out)
    }

    pub fn mirror_item_files_to_disk(&self, item_id: i64) -> Result<(), String> {
        let Some(item) = self.get_item(item_id)? else {
            return Ok(());
        };
        let (track_slug, course_code): (String, String) = self
            .conn
            .query_row(
                "SELECT t.slug, c.code FROM courses c JOIN tracks t ON t.id = c.track_id WHERE c.id = ?1",
                [item.course_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| format!("lookup course/track: {e}"))?;
        let dir = self
            .workspaces_dir
            .join(sanitize_segment(&track_slug))
            .join(sanitize_segment(&course_code))
            .join(sanitize_segment(&item.slug));
        std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir workspace: {e}"))?;
        for (name, content) in self.merged_files(&item)? {
            if let Ok(safe) = sanitize_filename(&name) {
                let _ = std::fs::write(dir.join(safe), content);
            }
        }
        Ok(())
    }

    pub fn record_run(
        &self,
        item_id: i64,
        mode: &str,
        ok: bool,
        duration_ms: i64,
        summary: &str,
        output: &Value,
    ) -> Result<RunRecord, String> {
        let now = Utc::now().to_rfc3339();
        let output_json = serde_json::to_string(output).unwrap_or_else(|_| "{}".into());
        self.conn
            .execute(
                "INSERT INTO runs(item_id, mode, ok, duration_ms, summary, output_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    item_id,
                    mode,
                    if ok { 1 } else { 0 },
                    duration_ms,
                    summary,
                    output_json,
                    now
                ],
            )
            .map_err(|e| format!("record_run: {e}"))?;
        let id = self.conn.last_insert_rowid();
        if mode == "test" && ok {
            self.set_item_passed(item_id, true)?;
        }
        Ok(RunRecord {
            id,
            item_id,
            mode: mode.to_string(),
            ok,
            duration_ms,
            summary: summary.to_string(),
            output: output.clone(),
            created_at: now,
        })
    }

    pub fn latest_run(&self, item_id: i64) -> Result<Option<RunRecord>, String> {
        self.conn
            .query_row(
                "SELECT id, item_id, mode, ok, duration_ms, summary, output_json, created_at
                 FROM runs WHERE item_id = ?1 ORDER BY id DESC LIMIT 1",
                [item_id],
                |r| {
                    let raw: String = r.get(6)?;
                    Ok(RunRecord {
                        id: r.get(0)?,
                        item_id: r.get(1)?,
                        mode: r.get(2)?,
                        ok: r.get::<_, i64>(3)? != 0,
                        duration_ms: r.get(4)?,
                        summary: r.get(5)?,
                        output: serde_json::from_str(&raw).unwrap_or_else(|_| json!({})),
                        created_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("latest_run: {e}"))
    }

    pub fn list_skills(&self, course_id: i64) -> Result<Vec<SkillEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, course_id, name, level, note, sort_order, updated_at
                 FROM skills WHERE course_id = ?1 ORDER BY sort_order ASC, id ASC",
            )
            .map_err(|e| format!("prepare skills: {e}"))?;
        let rows = stmt
            .query_map([course_id], |r| {
                Ok(SkillEntry {
                    id: r.get(0)?,
                    course_id: r.get(1)?,
                    name: r.get(2)?,
                    level: r.get(3)?,
                    note: r.get(4)?,
                    sort_order: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            })
            .map_err(|e| format!("query skills: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect skills: {e}"))
    }

    pub fn upsert_skill(
        &self,
        course_id: i64,
        name: &str,
        level: i64,
        note: &str,
        sort_order: i64,
    ) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        let clamped = level.clamp(0, 5);
        self.conn
            .execute(
                "INSERT INTO skills(course_id, name, level, note, sort_order, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(course_id, name) DO UPDATE SET
                    level = excluded.level,
                    note = excluded.note,
                    updated_at = excluded.updated_at",
                params![course_id, name, clamped, note, sort_order, now],
            )
            .map_err(|e| format!("upsert_skill: {e}"))?;
        Ok(())
    }

    /// Full workspace snapshot for the web UI and `learn_state` MCP tool.
    pub fn snapshot(&self) -> Result<Value, String> {
        let tracks = self.list_tracks()?;
        let active_track_slug = self
            .get_kv("active_track")?
            .filter(|s| tracks.iter().any(|t| t.slug == *s))
            .or_else(|| tracks.first().map(|t| t.slug.clone()))
            .unwrap_or_else(|| "wgu-bscs".into());
        let active_track = tracks
            .iter()
            .find(|t| t.slug == active_track_slug)
            .or_else(|| tracks.first())
            .cloned();

        let courses = if let Some(ref t) = active_track {
            self.list_courses(t.id)?
        } else {
            Vec::new()
        };

        let active_course_code = self
            .get_kv("active_course")?
            .filter(|code| courses.iter().any(|c| c.code.eq_ignore_ascii_case(code)))
            .or_else(|| {
                courses
                    .iter()
                    .find(|c| c.status == "active")
                    .or_else(|| courses.first())
                    .map(|c| c.code.clone())
            })
            .unwrap_or_default();
        let active_course = courses
            .iter()
            .find(|c| c.code.eq_ignore_ascii_case(&active_course_code))
            .or_else(|| courses.first())
            .cloned();

        let (items, skills) = if let Some(ref c) = active_course {
            (self.list_items(c.id)?, self.list_skills(c.id)?)
        } else {
            (Vec::new(), Vec::new())
        };

        let active_item_slug = self
            .get_kv("active_item")?
            .filter(|slug| items.iter().any(|it| it.slug.eq_ignore_ascii_case(slug)))
            .or_else(|| items.first().map(|it| it.slug.clone()))
            .unwrap_or_default();
        let active_item = items
            .iter()
            .find(|it| it.slug.eq_ignore_ascii_case(&active_item_slug))
            .or_else(|| items.first())
            .cloned();

        let (active_drafts, latest_run) = if let Some(ref it) = active_item {
            (self.get_drafts(it.id)?, self.latest_run(it.id)?)
        } else {
            (BTreeMap::new(), None)
        };

        let completed_credits: i64 = courses
            .iter()
            .filter(|c| c.status == "completed")
            .map(|c| c.credits)
            .sum();

        let review_summary = self.review_analytics(active_course.as_ref().map(|c| c.id))?;
        let all_due_count = self.count_due_cards_for_track(active_track.as_ref().map(|t| t.id))?;
        let active_card = self
            .get_kv("active_card_id")?
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|id| self.get_card(id).ok().flatten());
        let active_card_draft = self.get_kv("active_card_draft")?.unwrap_or_default();
        let stage = self.get_stage()?;
        let annotations = self.get_annotations()?;
        let gate = self.get_gate()?;
        let presence = self.get_presence();
        let recent_events = self.recent_events(15)?;
        let misconceptions = self.list_misconceptions()?;
        let blocks = self.list_blocks(active_course.as_ref().map(|c| c.id))?;

        Ok(json!({
            "tracks": tracks,
            "active_track": active_track,
            "courses": courses,
            "active_course": active_course,
            "completed_credits": completed_credits,
            "items": items,
            "active_item": active_item,
            "active_drafts": active_drafts,
            "latest_run": latest_run,
            "skills": skills,
            "review_summary": review_summary,
            "all_due_count": all_due_count,
            "active_card": active_card,
            "active_card_draft": active_card_draft,
            "coach_note": self.get_kv("coach_note")?.unwrap_or_default(),
            "stage": stage,
            "annotations": annotations,
            "gate": gate,
            "presence": presence,
            "recent_events": recent_events,
            "misconceptions": misconceptions,
            "blocks": blocks,
        }))
    }

    /* ---------- Infinite Living Stream Blocks ---------- */

    pub fn list_blocks(&self, course_id: Option<i64>) -> Result<Vec<StreamBlock>, String> {
        let mut out = Vec::new();
        let row_fn = |r: &rusqlite::Row<'_>| -> rusqlite::Result<StreamBlock> {
            let payload_raw: String = r.get(6)?;
            let response_raw: String = r.get(7)?;
            Ok(StreamBlock {
                id: r.get(0)?,
                course_id: r.get(1)?,
                seq: r.get(2)?,
                kind: r.get(3)?,
                title: r.get(4)?,
                body_md: r.get(5)?,
                payload: serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({})),
                response: serde_json::from_str(&response_raw).unwrap_or_else(|_| json!({})),
                status: r.get(8)?,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        };
        if let Some(cid) = course_id {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, course_id, seq, kind, title, body_md, payload_json, response_json, status, created_at, updated_at
                     FROM stream_blocks WHERE course_id = ?1 ORDER BY seq ASC LIMIT 120",
                )
                .map_err(|e| format!("prepare list_blocks: {e}"))?;
            let rows = stmt
                .query_map([cid], row_fn)
                .map_err(|e| format!("query list_blocks: {e}"))?;
            for row in rows {
                out.push(row.map_err(|e| format!("row list_blocks: {e}"))?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, course_id, seq, kind, title, body_md, payload_json, response_json, status, created_at, updated_at
                     FROM stream_blocks WHERE course_id IS NULL ORDER BY seq ASC LIMIT 120",
                )
                .map_err(|e| format!("prepare list_blocks null: {e}"))?;
            let rows = stmt
                .query_map([], row_fn)
                .map_err(|e| format!("query list_blocks null: {e}"))?;
            for row in rows {
                out.push(row.map_err(|e| format!("row list_blocks null: {e}"))?);
            }
        }
        Ok(out)
    }

    pub fn get_block(&self, id: &str) -> Result<Option<StreamBlock>, String> {
        self.conn
            .query_row(
                "SELECT id, course_id, seq, kind, title, body_md, payload_json, response_json, status, created_at, updated_at
                 FROM stream_blocks WHERE id = ?1",
                [id],
                |r| {
                    let payload_raw: String = r.get(6)?;
                    let response_raw: String = r.get(7)?;
                    Ok(StreamBlock {
                        id: r.get(0)?,
                        course_id: r.get(1)?,
                        seq: r.get(2)?,
                        kind: r.get(3)?,
                        title: r.get(4)?,
                        body_md: r.get(5)?,
                        payload: serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({})),
                        response: serde_json::from_str(&response_raw).unwrap_or_else(|_| json!({})),
                        status: r.get(8)?,
                        created_at: r.get(9)?,
                        updated_at: r.get(10)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("get_block: {e}"))
    }

    pub fn append_block(
        &self,
        course_id: Option<i64>,
        kind: &str,
        title: &str,
        body_md: &str,
        payload: Value,
    ) -> Result<StreamBlock, String> {
        let clean_kind = match kind {
            "concept" | "interactive" | "question" | "code" | "card" | "divider" => kind,
            _ => "concept",
        };
        let next_seq: i64 = match course_id {
            Some(cid) => self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM stream_blocks WHERE course_id = ?1",
                    [cid],
                    |r| r.get(0),
                )
                .unwrap_or(1),
            None => self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM stream_blocks WHERE course_id IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(1),
        };
        let id = uuid::Uuid::new_v4().simple().to_string()[..10].to_string();
        let now = Utc::now().to_rfc3339();
        let payload_str = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
        self.conn
            .execute(
                "INSERT INTO stream_blocks(id, course_id, seq, kind, title, body_md, payload_json, response_json, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '{}', 'active', ?8, ?8)",
                params![id, course_id, next_seq, clean_kind, title, body_md, payload_str, now],
            )
            .map_err(|e| format!("append_block: {e}"))?;
        let _ = self.log_event(
            "block_append",
            &format!("Tutor appended {clean_kind} block: {title}"),
            &json!({ "id": id, "kind": clean_kind, "title": title }),
        );
        self.get_block(&id)?
            .ok_or_else(|| "append_block missing".into())
    }

    pub fn update_block(
        &self,
        id: &str,
        title: Option<&str>,
        body_md: Option<&str>,
        payload: Option<Value>,
        status: Option<&str>,
    ) -> Result<StreamBlock, String> {
        let existing = self
            .get_block(id)?
            .ok_or_else(|| format!("block not found: {id}"))?;
        let new_title = title.unwrap_or(&existing.title);
        let new_body = body_md.unwrap_or(&existing.body_md);
        let new_payload = if let Some(p) = payload {
            if let (Some(dst), Some(src)) =
                (existing.payload.clone().as_object_mut(), p.as_object())
            {
                let mut merged = dst.clone();
                for (k, v) in src {
                    merged.insert(k.clone(), v.clone());
                }
                Value::Object(merged)
            } else {
                p
            }
        } else {
            existing.payload
        };
        let new_status = status.unwrap_or(&existing.status);
        let now = Utc::now().to_rfc3339();
        let payload_str = serde_json::to_string(&new_payload).unwrap_or_else(|_| "{}".into());
        self.conn
            .execute(
                "UPDATE stream_blocks SET title = ?2, body_md = ?3, payload_json = ?4, status = ?5, updated_at = ?6 WHERE id = ?1",
                params![id, new_title, new_body, payload_str, new_status, now],
            )
            .map_err(|e| format!("update_block: {e}"))?;
        self.get_block(id)?
            .ok_or_else(|| "update_block missing".into())
    }

    pub fn save_block_response(
        &self,
        id: &str,
        response_patch: Value,
        status: Option<&str>,
    ) -> Result<StreamBlock, String> {
        let existing = self
            .get_block(id)?
            .ok_or_else(|| format!("block not found: {id}"))?;
        let merged = if let (Some(mut dst), Some(src)) = (
            existing.response.as_object().cloned(),
            response_patch.as_object(),
        ) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
            Value::Object(dst)
        } else {
            response_patch
        };
        let new_status = status.unwrap_or(&existing.status);
        let now = Utc::now().to_rfc3339();
        let resp_str = serde_json::to_string(&merged).unwrap_or_else(|_| "{}".into());
        self.conn
            .execute(
                "UPDATE stream_blocks SET response_json = ?2, status = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, resp_str, new_status, now],
            )
            .map_err(|e| format!("save_block_response: {e}"))?;
        self.get_block(id)?
            .ok_or_else(|| "save_block_response missing".into())
    }

    pub fn clear_blocks(&self, course_id: Option<i64>) -> Result<(), String> {
        match course_id {
            Some(cid) => {
                self.conn
                    .execute("DELETE FROM stream_blocks WHERE course_id = ?1", [cid])
                    .map_err(|e| format!("clear_blocks: {e}"))?;
            }
            None => {
                self.conn
                    .execute("DELETE FROM stream_blocks WHERE course_id IS NULL", [])
                    .map_err(|e| format!("clear_blocks null: {e}"))?;
            }
        }
        let _ = self.log_event("stream_clear", "Cleared active stream", &json!({}));
        Ok(())
    }

    /* ---------- Generative Stage, Annotations, Gate & Live Telemetry ---------- */

    pub fn get_stage(&self) -> Result<Option<Value>, String> {
        let Some(raw) = self.get_kv("active_stage")? else {
            return Ok(None);
        };
        if raw.trim().is_empty() {
            return Ok(None);
        }
        Ok(serde_json::from_str::<Value>(&raw).ok())
    }

    pub fn set_stage(
        &self,
        title: &str,
        subtitle: &str,
        layout: &str,
        html: &str,
        state: Value,
    ) -> Result<Value, String> {
        let clean_layout = match layout {
            "split" | "replace" => layout,
            _ => "replace",
        };
        let stage = json!({
            "id": uuid::Uuid::new_v4().simple().to_string()[..10].to_string(),
            "title": title.trim(),
            "subtitle": subtitle.trim(),
            "layout": clean_layout,
            "html": html,
            "state": state,
            "updated_at": Utc::now().to_rfc3339(),
        });
        let raw = serde_json::to_string(&stage).map_err(|e| format!("serialize stage: {e}"))?;
        self.set_kv("active_stage", &raw)?;
        Ok(stage)
    }

    pub fn update_stage_state(&self, patch: Value) -> Result<Option<Value>, String> {
        let Some(mut stage) = self.get_stage()? else {
            return Ok(None);
        };
        if let Some(obj) = stage.as_object_mut() {
            if let (Some(cur), Some(p)) = (
                obj.get_mut("state").and_then(|v| v.as_object_mut()),
                patch.as_object(),
            ) {
                for (k, v) in p {
                    cur.insert(k.clone(), v.clone());
                }
            } else {
                obj.insert("state".into(), patch);
            }
            obj.insert("updated_at".into(), json!(Utc::now().to_rfc3339()));
        }
        let raw = serde_json::to_string(&stage).map_err(|e| format!("serialize stage: {e}"))?;
        self.set_kv("active_stage", &raw)?;
        Ok(Some(stage))
    }

    pub fn clear_stage(&self) -> Result<(), String> {
        self.set_kv("active_stage", "")
    }

    pub fn get_annotations(&self) -> Result<Vec<Value>, String> {
        let Some(raw) = self.get_kv("annotations")? else {
            return Ok(Vec::new());
        };
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_str::<Vec<Value>>(&raw).unwrap_or_default())
    }

    pub fn set_annotations(&self, list: Vec<Value>) -> Result<Vec<Value>, String> {
        let cleaned: Vec<Value> = list
            .into_iter()
            .filter_map(|v| {
                let line = v["line"].as_i64()?;
                let text = v["text"].as_str()?.trim().to_string();
                if line < 1 || text.is_empty() {
                    return None;
                }
                let file = v["file"].as_str().unwrap_or("").trim().to_string();
                let tone = match v["tone"].as_str().unwrap_or("socratic") {
                    "warn" | "praise" | "socratic" => v["tone"].as_str().unwrap_or("socratic"),
                    _ => "socratic",
                };
                Some(json!({
                    "file": file,
                    "line": line,
                    "tone": tone,
                    "text": text,
                }))
            })
            .collect();
        let raw =
            serde_json::to_string(&cleaned).map_err(|e| format!("serialize annotations: {e}"))?;
        self.set_kv("annotations", &raw)?;
        Ok(cleaned)
    }

    pub fn get_gate(&self) -> Result<Option<Value>, String> {
        let Some(raw) = self.get_kv("run_gate")? else {
            return Ok(None);
        };
        if raw.trim().is_empty() {
            return Ok(None);
        }
        Ok(serde_json::from_str::<Value>(&raw).ok())
    }

    pub fn set_gate(&self, question: &str, hint: &str) -> Result<Value, String> {
        let gate = json!({
            "question": question.trim(),
            "hint": hint.trim(),
            "armed_at": Utc::now().to_rfc3339(),
        });
        let raw = serde_json::to_string(&gate).map_err(|e| format!("serialize gate: {e}"))?;
        self.set_kv("run_gate", &raw)?;
        Ok(gate)
    }

    pub fn clear_gate(&self) -> Result<(), String> {
        self.set_kv("run_gate", "")
    }

    pub fn get_presence(&self) -> String {
        match self.get_kv("presence").ok().flatten().as_deref() {
            Some("oncall") => "oncall".into(),
            _ => "copilot".into(),
        }
    }

    pub fn set_presence(&self, mode: &str) -> Result<String, String> {
        let clean = match mode {
            "oncall" => "oncall",
            _ => "copilot",
        };
        self.set_kv("presence", clean)?;
        Ok(clean.into())
    }

    pub fn list_misconceptions(&self) -> Result<Vec<Value>, String> {
        let Some(raw) = self.get_kv("misconceptions")? else {
            return Ok(Vec::new());
        };
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_str::<Vec<Value>>(&raw).unwrap_or_default())
    }

    pub fn upsert_misconception(
        &self,
        topic: &str,
        note: &str,
        resolved: bool,
    ) -> Result<Vec<Value>, String> {
        let topic = topic.trim();
        if topic.is_empty() {
            return Err("topic required".into());
        }
        let mut list = self.list_misconceptions()?;
        if resolved {
            list.retain(|m| {
                !m["topic"]
                    .as_str()
                    .unwrap_or("")
                    .eq_ignore_ascii_case(topic)
            });
        } else {
            let entry = json!({
                "topic": topic,
                "note": note.trim(),
                "updated_at": Utc::now().to_rfc3339(),
            });
            if let Some(slot) = list.iter_mut().find(|m| {
                m["topic"]
                    .as_str()
                    .unwrap_or("")
                    .eq_ignore_ascii_case(topic)
            }) {
                *slot = entry;
            } else {
                list.push(entry);
            }
            if list.len() > 40 {
                let drop_n = list.len() - 40;
                list.drain(0..drop_n);
            }
        }
        let raw =
            serde_json::to_string(&list).map_err(|e| format!("serialize misconceptions: {e}"))?;
        self.set_kv("misconceptions", &raw)?;
        Ok(list)
    }

    pub fn log_event(&self, kind: &str, summary: &str, payload: &Value) -> Result<Value, String> {
        let now = Utc::now().to_rfc3339();
        let payload_json = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
        self.conn
            .execute(
                "INSERT INTO workspace_events(kind, summary, payload_json, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![kind, summary, payload_json, now],
            )
            .map_err(|e| format!("log_event: {e}"))?;
        let id = self.conn.last_insert_rowid();
        let _ = self.conn.execute(
            "DELETE FROM workspace_events
             WHERE id NOT IN (SELECT id FROM workspace_events ORDER BY id DESC LIMIT 80)",
            [],
        );
        Ok(json!({
            "id": id,
            "kind": kind,
            "summary": summary,
            "payload": payload,
            "created_at": now,
        }))
    }

    pub fn recent_events(&self, limit: usize) -> Result<Vec<Value>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, kind, summary, payload_json, created_at
                 FROM workspace_events ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|e| format!("prepare recent_events: {e}"))?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                let payload_raw: String = r.get(3)?;
                let payload =
                    serde_json::from_str::<Value>(&payload_raw).unwrap_or_else(|_| json!({}));
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "kind": r.get::<_, String>(1)?,
                    "summary": r.get::<_, String>(2)?,
                    "payload": payload,
                    "created_at": r.get::<_, String>(4)?,
                }))
            })
            .map_err(|e| format!("query recent_events: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect recent_events: {e}"))
    }

    /* ---------- Spaced Repetition (FSRS-6) Flashcards ---------- */

    pub fn cards_empty_for_course(&self, course_id: i64) -> Result<bool, String> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM cards WHERE course_id = ?1",
                [course_id],
                |r| r.get(0),
            )
            .map_err(|e| format!("count cards: {e}"))?;
        Ok(count == 0)
    }

    pub fn desired_retention(&self) -> f64 {
        self.get_kv("desired_retention")
            .ok()
            .flatten()
            .and_then(|s| s.parse::<f64>().ok())
            .map(|v| v.clamp(0.75, 0.97))
            .unwrap_or(fsrs::DEFAULT_DESIRED_RETENTION)
    }

    pub fn set_desired_retention(&self, val: f64) -> Result<f64, String> {
        let clamped = val.clamp(0.75, 0.97);
        self.set_kv("desired_retention", &format!("{clamped:.2}"))?;
        Ok(clamped)
    }

    fn card_from_row(
        r: &rusqlite::Row<'_>,
        now: DateTime<Utc>,
        retention: f64,
    ) -> rusqlite::Result<CardView> {
        let tags_raw: String = r.get(8)?;
        let tags: Vec<String> = serde_json::from_str(&tags_raw).unwrap_or_default();
        let state: String = r.get(11)?;
        let stability: f64 = r.get(12)?;
        let difficulty: f64 = r.get(13)?;
        let reps: i64 = r.get(14)?;
        let lapses: i64 = r.get(15)?;
        let due_at: String = r.get(16)?;
        let last_review_at: Option<String> = r.get(17)?;
        let suspended = r.get::<_, i64>(10)? != 0;

        let last_dt = last_review_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc));
        let due_dt = DateTime::parse_from_rfc3339(&due_at)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or(now);

        let mem = MemoryState {
            state: state.clone(),
            stability,
            difficulty,
            reps,
            lapses,
            last_review_at: last_dt,
        };
        let retrievability =
            fsrs::current_retrievability(&mem, now).map(|v| (v * 1000.0).round() / 1000.0);
        let is_due = !suspended && (state == "new" || due_dt <= now);
        let is_leech = lapses >= 4;
        let previews = fsrs::preview_all(&mem, now, retention);

        Ok(CardView {
            id: r.get(0)?,
            course_id: r.get(1)?,
            course_code: r.get(2)?,
            slug: r.get(3)?,
            skill: r.get(4)?,
            card_kind: r.get(5)?,
            front_md: r.get(6)?,
            back_md: r.get(7)?,
            hint_md: r.get(18)?,
            tags,
            source_item_slug: r.get(9)?,
            suspended,
            state,
            stability,
            difficulty,
            reps,
            lapses,
            due_at,
            last_review_at,
            retrievability,
            is_due,
            is_leech,
            previews,
        })
    }

    pub fn get_card(&self, card_id: i64) -> Result<Option<CardView>, String> {
        let now = Utc::now();
        let retention = self.desired_retention();
        self.conn
            .query_row(
                "SELECT cd.id, cd.course_id, c.code, cd.slug, cd.skill, cd.card_kind,
                        cd.front_md, cd.back_md, cd.tags_json, cd.source_item_slug,
                        cd.suspended, cd.state, cd.stability, cd.difficulty, cd.reps,
                        cd.lapses, cd.due_at, cd.last_review_at, cd.hint_md
                 FROM cards cd
                 JOIN courses c ON c.id = cd.course_id
                 WHERE cd.id = ?1",
                [card_id],
                |r| Self::card_from_row(r, now, retention),
            )
            .optional()
            .map_err(|e| format!("get_card: {e}"))
    }

    pub fn get_card_by_slug(&self, course_id: i64, slug: &str) -> Result<Option<CardView>, String> {
        let now = Utc::now();
        let retention = self.desired_retention();
        self.conn
            .query_row(
                "SELECT cd.id, cd.course_id, c.code, cd.slug, cd.skill, cd.card_kind,
                        cd.front_md, cd.back_md, cd.tags_json, cd.source_item_slug,
                        cd.suspended, cd.state, cd.stability, cd.difficulty, cd.reps,
                        cd.lapses, cd.due_at, cd.last_review_at, cd.hint_md
                 FROM cards cd
                 JOIN courses c ON c.id = cd.course_id
                 WHERE cd.course_id = ?1 AND lower(cd.slug) = lower(?2)",
                params![course_id, slug],
                |r| Self::card_from_row(r, now, retention),
            )
            .optional()
            .map_err(|e| format!("get_card_by_slug: {e}"))
    }

    pub fn upsert_card(&self, input: &UpsertCardInput) -> Result<CardView, String> {
        let course = self
            .get_course_by_code(&input.course_code)?
            .ok_or_else(|| format!("course not found: {}", input.course_code))?;
        let front = input.front_md.trim();
        let back = input.back_md.trim();
        if front.is_empty() || back.is_empty() {
            return Err("front_md and back_md are required".into());
        }
        let kind = match input
            .card_kind
            .as_deref()
            .unwrap_or("recall")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "recall" => "recall",
            "cloze" => "cloze",
            "code_predict" | "code" => "code_predict",
            "feynman" => "feynman",
            other => {
                return Err(format!(
                    "invalid card_kind '{other}' (expected recall|cloze|code_predict|feynman)"
                ));
            }
        };
        let slug = input
            .slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_segment)
            .unwrap_or_else(|| {
                let short = uuid::Uuid::new_v4().simple().to_string();
                format!("card-{}", &short[..8])
            });
        let skill = input.skill.as_deref().unwrap_or("").trim();
        let hint = input.hint_md.as_deref().unwrap_or("").trim();
        let source_item = input.source_item_slug.as_deref().unwrap_or("").trim();
        let tags_json = serde_json::to_string(&input.tags.clone().unwrap_or_default())
            .unwrap_or_else(|_| "[]".into());
        let now = Utc::now().to_rfc3339();

        self.conn
            .execute(
                "INSERT INTO cards(
                    course_id, slug, skill, card_kind, front_md, back_md, hint_md,
                    tags_json, source_item_slug, due_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(course_id, slug) DO UPDATE SET
                    skill = excluded.skill,
                    card_kind = excluded.card_kind,
                    front_md = excluded.front_md,
                    back_md = excluded.back_md,
                    hint_md = excluded.hint_md,
                    tags_json = excluded.tags_json,
                    source_item_slug = excluded.source_item_slug,
                    updated_at = excluded.updated_at",
                params![
                    course.id,
                    slug,
                    skill,
                    kind,
                    front,
                    back,
                    hint,
                    tags_json,
                    source_item,
                    now,
                    now,
                    now
                ],
            )
            .map_err(|e| format!("upsert_card: {e}"))?;

        self.get_card_by_slug(course.id, &slug)?
            .ok_or_else(|| "card missing after upsert".into())
    }

    pub fn delete_card(&self, card_id: i64) -> Result<bool, String> {
        let changed = self
            .conn
            .execute("DELETE FROM cards WHERE id = ?1", [card_id])
            .map_err(|e| format!("delete_card: {e}"))?;
        Ok(changed > 0)
    }

    pub fn set_card_suspended(&self, card_id: i64, suspended: bool) -> Result<CardView, String> {
        let now = Utc::now().to_rfc3339();
        let changed = self
            .conn
            .execute(
                "UPDATE cards SET suspended = ?1, updated_at = ?2 WHERE id = ?3",
                params![if suspended { 1 } else { 0 }, now, card_id],
            )
            .map_err(|e| format!("set_card_suspended: {e}"))?;
        if changed == 0 {
            return Err(format!("card not found: {card_id}"));
        }
        self.get_card(card_id)?
            .ok_or_else(|| format!("card missing: {card_id}"))
    }

    pub fn review_card(
        &self,
        card_id: i64,
        rating_num: i64,
        response_ms: i64,
        user_answer: &str,
    ) -> Result<ReviewResult, String> {
        let rating = Rating::from_i64(rating_num)?;
        let card = self
            .get_card(card_id)?
            .ok_or_else(|| format!("card not found: {card_id}"))?;
        let now = Utc::now();
        let retention = self.desired_retention();
        let last_dt = card
            .last_review_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc));

        let mem = MemoryState {
            state: card.state.clone(),
            stability: card.stability,
            difficulty: card.difficulty,
            reps: card.reps,
            lapses: card.lapses,
            last_review_at: last_dt,
        };
        let out = fsrs::schedule(&mem, rating, now, retention);
        let now_str = now.to_rfc3339();
        let due_str = out.due_at.to_rfc3339();

        self.conn
            .execute(
                "UPDATE cards SET
                    state = ?1, stability = ?2, difficulty = ?3,
                    reps = ?4, lapses = ?5, due_at = ?6,
                    last_review_at = ?7, updated_at = ?8
                 WHERE id = ?9",
                params![
                    out.state,
                    out.stability,
                    out.difficulty,
                    out.reps,
                    out.lapses,
                    due_str,
                    now_str,
                    now_str,
                    card_id
                ],
            )
            .map_err(|e| format!("update card schedule: {e}"))?;

        self.conn
            .execute(
                "INSERT INTO card_reviews(
                    card_id, rating, elapsed_days, scheduled_days, response_ms, user_answer,
                    prev_state, prev_stability, prev_difficulty, prev_reps, prev_lapses,
                    prev_due_at, prev_last_review_at, reviewed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    card_id,
                    rating_num,
                    out.elapsed_days,
                    out.scheduled_days,
                    response_ms.max(0),
                    user_answer,
                    card.state,
                    card.stability,
                    card.difficulty,
                    card.reps,
                    card.lapses,
                    card.due_at,
                    card.last_review_at,
                    now_str
                ],
            )
            .map_err(|e| format!("insert card_review: {e}"))?;
        let review_id = self.conn.last_insert_rowid();

        let updated = self
            .get_card(card_id)?
            .ok_or_else(|| "card missing after review".to_string())?;

        Ok(ReviewResult {
            review_id,
            card: updated,
            interval_label: out.interval_label,
            scheduled_days: out.scheduled_days,
        })
    }

    pub fn undo_last_review(&self, course_id: Option<i64>) -> Result<Option<CardView>, String> {
        struct UndoSnapshot {
            rev_id: i64,
            card_id: i64,
            state: String,
            stability: f64,
            difficulty: f64,
            reps: i64,
            lapses: i64,
            due_at: String,
            last_rev: Option<String>,
        }

        let parse_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<UndoSnapshot> {
            Ok(UndoSnapshot {
                rev_id: r.get(0)?,
                card_id: r.get(1)?,
                state: r.get(2)?,
                stability: r.get(3)?,
                difficulty: r.get(4)?,
                reps: r.get(5)?,
                lapses: r.get(6)?,
                due_at: r.get(7)?,
                last_rev: r.get(8)?,
            })
        };

        let row: Option<UndoSnapshot> = if let Some(cid) = course_id {
            self.conn
                .query_row(
                    "SELECT r.id, r.card_id, r.prev_state, r.prev_stability, r.prev_difficulty,
                            r.prev_reps, r.prev_lapses, r.prev_due_at, r.prev_last_review_at
                     FROM card_reviews r
                     JOIN cards cd ON cd.id = r.card_id
                     WHERE cd.course_id = ?1
                     ORDER BY r.id DESC LIMIT 1",
                    [cid],
                    parse_row,
                )
                .optional()
                .map_err(|e| format!("find last review: {e}"))?
        } else {
            self.conn
                .query_row(
                    "SELECT id, card_id, prev_state, prev_stability, prev_difficulty,
                            prev_reps, prev_lapses, prev_due_at, prev_last_review_at
                     FROM card_reviews ORDER BY id DESC LIMIT 1",
                    [],
                    parse_row,
                )
                .optional()
                .map_err(|e| format!("find last review: {e}"))?
        };

        let Some(snap) = row else {
            return Ok(None);
        };

        let now = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "UPDATE cards SET
                    state = ?1, stability = ?2, difficulty = ?3,
                    reps = ?4, lapses = ?5, due_at = ?6,
                    last_review_at = ?7, updated_at = ?8
                 WHERE id = ?9",
                params![
                    snap.state,
                    snap.stability,
                    snap.difficulty,
                    snap.reps,
                    snap.lapses,
                    snap.due_at,
                    snap.last_rev,
                    now,
                    snap.card_id
                ],
            )
            .map_err(|e| format!("restore card on undo: {e}"))?;
        self.conn
            .execute("DELETE FROM card_reviews WHERE id = ?1", [snap.rev_id])
            .map_err(|e| format!("delete review on undo: {e}"))?;

        self.get_card(snap.card_id)
    }

    /// List cards with optional scope (`course_id`), filter (`due` | `all` | `leeches` | `new` | `cram`),
    /// and optional `skill`. For `due` and `cram`, cards are interleaved across skills by urgency.
    pub fn list_cards(
        &self,
        course_id: Option<i64>,
        filter: &str,
        skill: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CardView>, String> {
        let now = Utc::now();
        let retention = self.desired_retention();
        let mut cards = if let Some(cid) = course_id {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT cd.id, cd.course_id, c.code, cd.slug, cd.skill, cd.card_kind,
                            cd.front_md, cd.back_md, cd.tags_json, cd.source_item_slug,
                            cd.suspended, cd.state, cd.stability, cd.difficulty, cd.reps,
                            cd.lapses, cd.due_at, cd.last_review_at, cd.hint_md
                     FROM cards cd
                     JOIN courses c ON c.id = cd.course_id
                     WHERE cd.course_id = ?1
                     ORDER BY cd.id ASC",
                )
                .map_err(|e| format!("prepare list_cards: {e}"))?;
            let rows = stmt
                .query_map([cid], |r| Self::card_from_row(r, now, retention))
                .map_err(|e| format!("query list_cards: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("collect list_cards: {e}"))?
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT cd.id, cd.course_id, c.code, cd.slug, cd.skill, cd.card_kind,
                            cd.front_md, cd.back_md, cd.tags_json, cd.source_item_slug,
                            cd.suspended, cd.state, cd.stability, cd.difficulty, cd.reps,
                            cd.lapses, cd.due_at, cd.last_review_at, cd.hint_md
                     FROM cards cd
                     JOIN courses c ON c.id = cd.course_id
                     ORDER BY cd.id ASC",
                )
                .map_err(|e| format!("prepare list_cards all: {e}"))?;
            let rows = stmt
                .query_map([], |r| Self::card_from_row(r, now, retention))
                .map_err(|e| format!("query list_cards all: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("collect list_cards all: {e}"))?
        };

        if let Some(sk) = skill.map(str::trim).filter(|s| !s.is_empty()) {
            cards.retain(|c| c.skill.eq_ignore_ascii_case(sk));
        }

        match filter {
            "due" => {
                cards.retain(|c| c.is_due);
                cards = interleave_queue(cards);
            }
            "leeches" | "weak" => {
                cards.retain(|c| {
                    !c.suspended
                        && (c.is_leech
                            || c.lapses >= 2
                            || c.retrievability.map(|r| r < 0.82).unwrap_or(false))
                });
                cards.sort_by(|a, b| {
                    b.lapses.cmp(&a.lapses).then_with(|| {
                        a.retrievability
                            .unwrap_or(1.0)
                            .total_cmp(&b.retrievability.unwrap_or(1.0))
                    })
                });
            }
            "new" => {
                cards.retain(|c| !c.suspended && c.state == "new");
            }
            "cram" => {
                cards.retain(|c| !c.suspended);
                cards = interleave_queue(cards);
            }
            _ => {}
        }

        if limit > 0 && cards.len() > limit {
            cards.truncate(limit);
        }
        Ok(cards)
    }

    pub fn count_due_cards_for_track(&self, track_id: Option<i64>) -> Result<i64, String> {
        let now = Utc::now().to_rfc3339();
        let count: i64 = if let Some(tid) = track_id {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM cards cd
                     JOIN courses c ON c.id = cd.course_id
                     WHERE c.track_id = ?1 AND cd.suspended = 0
                       AND (cd.state = 'new' OR cd.due_at <= ?2)",
                    params![tid, now],
                    |r| r.get(0),
                )
                .map_err(|e| format!("count due track: {e}"))?
        } else {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM cards
                     WHERE suspended = 0 AND (state = 'new' OR due_at <= ?1)",
                    [now],
                    |r| r.get(0),
                )
                .map_err(|e| format!("count due all: {e}"))?
        };
        Ok(count)
    }

    pub fn review_analytics(&self, course_id: Option<i64>) -> Result<Value, String> {
        let now = Utc::now();
        let retention = self.desired_retention();
        let cards = self.list_cards(course_id, "all", None, 0)?;

        let mut due_now = 0_i64;
        let mut new_count = 0_i64;
        let mut learning_count = 0_i64;
        let mut review_count = 0_i64;
        let mut mastered_count = 0_i64;
        let mut leech_count = 0_i64;
        let mut active_cards = 0_i64;

        let today = now.date_naive();
        let mut forecast = vec![0_i64; 14];

        // Per-skill memory health aggregation.
        #[derive(Default)]
        struct SkillAgg {
            total: i64,
            due: i64,
            leeches: i64,
            ret_sum: f64,
            ret_n: i64,
            stab_sum: f64,
            stab_n: i64,
        }
        let mut by_skill: BTreeMap<String, SkillAgg> = BTreeMap::new();

        for c in &cards {
            if c.suspended {
                continue;
            }
            active_cards += 1;
            if c.is_due {
                due_now += 1;
            }
            match c.state.as_str() {
                "new" => new_count += 1,
                "learning" | "relearning" => learning_count += 1,
                _ => {
                    review_count += 1;
                    if c.stability >= 14.0 {
                        mastered_count += 1;
                    }
                }
            }
            if c.is_leech {
                leech_count += 1;
            }

            // Forecast bucket for non-new due dates.
            if c.state != "new"
                && let Ok(dt) = DateTime::parse_from_rfc3339(&c.due_at)
            {
                let diff = (dt.with_timezone(&Utc).date_naive() - today).num_days();
                if diff <= 0 {
                    forecast[0] += 1;
                } else if (diff as usize) < forecast.len() {
                    forecast[diff as usize] += 1;
                }
            }

            let sk = if c.skill.is_empty() {
                "General".to_string()
            } else {
                c.skill.clone()
            };
            let agg = by_skill.entry(sk).or_default();
            agg.total += 1;
            if c.is_due {
                agg.due += 1;
            }
            if c.is_leech {
                agg.leeches += 1;
            }
            if let Some(r) = c.retrievability {
                agg.ret_sum += r;
                agg.ret_n += 1;
            }
            if c.stability > 0.0 {
                agg.stab_sum += c.stability;
                agg.stab_n += 1;
            }
        }

        let today_start = format!("{}T00:00:00+00:00", today.format("%Y-%m-%d"));
        let week_start = (now - ChronoDuration::days(7)).to_rfc3339();

        let (reviewed_today, reviews_7d, passed_7d, avg_ms_7d, can_undo) =
            if let Some(cid) = course_id {
                let rev_today: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM card_reviews r
                     JOIN cards cd ON cd.id = r.card_id
                     WHERE cd.course_id = ?1 AND r.reviewed_at >= ?2",
                        params![cid, today_start],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let (r7, p7, avg_ms): (i64, i64, f64) = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*),
                            COALESCE(SUM(CASE WHEN r.rating >= 2 THEN 1 ELSE 0 END), 0),
                            COALESCE(AVG(NULLIF(r.response_ms, 0)), 0.0)
                     FROM card_reviews r
                     JOIN cards cd ON cd.id = r.card_id
                     WHERE cd.course_id = ?1 AND r.reviewed_at >= ?2",
                        params![cid, week_start],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap_or((0, 0, 0.0));
                let has_rev: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM card_reviews r
                     JOIN cards cd ON cd.id = r.card_id
                     WHERE cd.course_id = ?1",
                        [cid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                (rev_today, r7, p7, avg_ms.round() as i64, has_rev > 0)
            } else {
                let rev_today: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM card_reviews WHERE reviewed_at >= ?1",
                        [&today_start],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let (r7, p7, avg_ms): (i64, i64, f64) = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*),
                            COALESCE(SUM(CASE WHEN rating >= 2 THEN 1 ELSE 0 END), 0),
                            COALESCE(AVG(NULLIF(response_ms, 0)), 0.0)
                     FROM card_reviews WHERE reviewed_at >= ?1",
                        [&week_start],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap_or((0, 0, 0.0));
                let has_rev: i64 = self
                    .conn
                    .query_row("SELECT COUNT(*) FROM card_reviews", [], |r| r.get(0))
                    .unwrap_or(0);
                (rev_today, r7, p7, avg_ms.round() as i64, has_rev > 0)
            };

        let retention_7d = if reviews_7d > 0 {
            Some(((passed_7d as f64 / reviews_7d as f64) * 1000.0).round() / 10.0)
        } else {
            None
        };

        let skill_health: Vec<Value> = by_skill
            .into_iter()
            .map(|(skill, a)| {
                let avg_ret = if a.ret_n > 0 {
                    Some(((a.ret_sum / a.ret_n as f64) * 1000.0).round() / 10.0)
                } else {
                    None
                };
                let avg_stab = if a.stab_n > 0 {
                    ((a.stab_sum / a.stab_n as f64) * 10.0).round() / 10.0
                } else {
                    0.0
                };
                json!({
                    "skill": skill,
                    "total_cards": a.total,
                    "due_cards": a.due,
                    "leeches": a.leeches,
                    "avg_retrievability_pct": avg_ret,
                    "avg_stability_days": avg_stab,
                })
            })
            .collect();

        let forecast_14d: Vec<Value> = forecast
            .into_iter()
            .enumerate()
            .map(|(i, count)| {
                let d = today + ChronoDuration::days(i as i64);
                let label = if i == 0 {
                    "Today".to_string()
                } else if i == 1 {
                    "Tmrw".to_string()
                } else {
                    d.format("%b %-d").to_string()
                };
                json!({ "day_offset": i, "label": label, "count": count })
            })
            .collect();

        Ok(json!({
            "total_cards": active_cards,
            "due_now": due_now,
            "new_count": new_count,
            "learning_count": learning_count,
            "review_count": review_count,
            "mastered_count": mastered_count,
            "leech_count": leech_count,
            "reviewed_today": reviewed_today,
            "reviews_7d": reviews_7d,
            "retention_7d_pct": retention_7d,
            "avg_response_ms_7d": avg_ms_7d,
            "desired_retention": retention,
            "can_undo": can_undo,
            "forecast_14d": forecast_14d,
            "skill_health": skill_health,
        }))
    }
}

/// Interleave cards across skills (Math Academy / Bjork desirable-difficulty interleaving):
/// learning/relearning cards first, then overdue reviews ordered by lowest retrievability,
/// then unseen new cards, round-robined across skills so consecutive cards test different concepts.
fn interleave_queue(cards: Vec<CardView>) -> Vec<CardView> {
    let mut learning = Vec::new();
    let mut reviews = Vec::new();
    let mut fresh = Vec::new();

    for c in cards {
        match c.state.as_str() {
            "learning" | "relearning" => learning.push(c),
            "new" => fresh.push(c),
            _ => reviews.push(c),
        }
    }

    learning.sort_by(|a, b| a.due_at.cmp(&b.due_at));
    reviews.sort_by(|a, b| {
        a.retrievability
            .unwrap_or(0.0)
            .total_cmp(&b.retrievability.unwrap_or(0.0))
            .then_with(|| a.due_at.cmp(&b.due_at))
    });

    fn round_robin_by_skill(list: Vec<CardView>) -> Vec<CardView> {
        let mut buckets: BTreeMap<String, VecDeque<CardView>> = BTreeMap::new();
        for c in list {
            let key = if c.skill.is_empty() {
                "General".to_string()
            } else {
                c.skill.clone()
            };
            buckets.entry(key).or_default().push_back(c);
        }
        let mut out = Vec::new();
        loop {
            let mut pushed = false;
            for q in buckets.values_mut() {
                if let Some(item) = q.pop_front() {
                    out.push(item);
                    pushed = true;
                }
            }
            if !pushed {
                break;
            }
        }
        out
    }

    let mut result = Vec::new();
    result.extend(round_robin_by_skill(learning));
    result.extend(round_robin_by_skill(reviews));
    result.extend(round_robin_by_skill(fresh));
    result
}

fn validate_target_date(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .map_err(|_| format!("invalid target_date '{trimmed}' (expected YYYY-MM-DD or empty)"))?;
    Ok(trimmed.to_string())
}

pub fn sanitize_filename(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.starts_with('.')
        || trimmed.starts_with('-')
        || trimmed.len() > 120
    {
        return Err(format!("invalid filename: {name}"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!("invalid characters in filename: {name}"));
    }
    Ok(trimmed.to_string())
}

fn sanitize_segment(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if clean.is_empty() {
        "default".into()
    } else {
        clean
    }
}
