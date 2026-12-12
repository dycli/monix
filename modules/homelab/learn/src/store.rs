//! SQLite storage for tracks, courses, study items, drafts, run history,
//! Socratic skill maps, and live workspace state, with disk mirroring of
//! editable code files under `<state>/workspaces/`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

pub struct Store {
    conn: Connection,
    workspaces_dir: PathBuf,
}

impl Store {
    pub fn open(state_dir: &Path) -> Result<Self, String> {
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
                );",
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
            "coach_note": self.get_kv("coach_note")?.unwrap_or_default(),
            "tutor_session_id": self.get_kv("tutor_session_id")?.unwrap_or_default(),
        }))
    }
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
