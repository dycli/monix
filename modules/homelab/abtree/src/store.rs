use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS password (
  role TEXT PRIMARY KEY CHECK (role IN ('admin', 'family')),
  salt TEXT NOT NULL,
  hash TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
  token TEXT PRIMARY KEY,
  role TEXT NOT NULL CHECK (role IN ('admin', 'family')),
  made TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS submissions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  created_at TEXT NOT NULL,
  contributor_name TEXT NOT NULL,
  contact TEXT NOT NULL DEFAULT '',
  person_id TEXT NOT NULL DEFAULT '',
  person_name TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL DEFAULT 'note' CHECK (kind IN ('note', 'correction', 'document', 'photo', 'feedback')),
  note TEXT NOT NULL DEFAULT '',
  file_orig_name TEXT NOT NULL DEFAULT '',
  file_stored_name TEXT NOT NULL DEFAULT '',
  file_mime TEXT NOT NULL DEFAULT '',
  file_size INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'reviewed', 'merged', 'dismissed')),
  reviewer_note TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

pub const DEFAULT_CLAUDE_MODEL: &str = "claude-sonnet-5-5";

const HASH_ROUNDS: usize = 100_000;

#[derive(Debug)]
pub enum Error {
    Bad(String),
    Missing,
    Db(rusqlite::Error),
    Io(std::io::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn bad<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Bad(msg.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Family,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Family => "family",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Passwords {
    pub admin: bool,
    pub family: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiConfig {
    pub has_key: bool,
    pub key_hint: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Submission {
    pub id: i64,
    pub created_at: String,
    pub contributor_name: String,
    pub contact: String,
    pub person_id: String,
    pub person_name: String,
    pub kind: String,
    pub note: String,
    pub file_orig_name: String,
    pub file_stored_name: String,
    pub file_mime: String,
    pub file_size: i64,
    pub status: String,
    pub reviewer_note: String,
}

pub struct NewSubmission {
    pub contributor_name: String,
    pub contact: String,
    pub person_id: String,
    pub person_name: String,
    pub kind: String,
    pub note: String,
    pub file_orig_name: String,
    pub file_stored_name: String,
    pub file_mime: String,
    pub file_size: i64,
}

#[derive(Debug, Deserialize)]
pub struct SubmissionPatch {
    pub status: Option<String>,
    pub reviewer_note: Option<String>,
}

pub struct Store {
    db: Connection,
    uploads_dir: PathBuf,
}

pub fn random_hex(nbytes: usize) -> String {
    let mut bytes = vec![0u8; nbytes];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("/dev/urandom");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_password(salt: &str, password: &str) -> String {
    let mut state = Sha256::digest(format!("abtree-v1:{salt}:{password}").as_bytes());
    for _ in 1..HASH_ROUNDS {
        let mut h = Sha256::new();
        h.update(state);
        h.update(salt.as_bytes());
        state = h.finalize();
    }
    state.iter().map(|b| format!("{b:02x}")).collect()
}

fn ct_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn verify_password(hashes: &[(Role, String, String)], password: &str) -> Option<Role> {
    let trimmed = password.trim();
    let mut matched = None;
    for (role, salt, expected) in hashes {
        if ct_eq(&hash_password(salt, trimmed), expected) {
            matched = Some(*role);
        }
    }
    matched
}

fn clean_text(label: &str, raw: &str, max: usize) -> Result<String> {
    let s = raw.trim();
    if s.chars().count() > max {
        return bad(format!("{label} exceeds {max} characters"));
    }
    Ok(s.to_owned())
}

/// Upgrade an existing `submissions` table whose CHECK constraint pre-dates `kind = 'feedback'`.
fn migrate_submissions_kind(db: &Connection) -> Result<()> {
    let sql: Option<String> = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'submissions'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(ddl) = sql else {
        return Ok(());
    };
    if ddl.contains("'feedback'") {
        return Ok(());
    }
    db.execute_batch(
        r#"
        BEGIN IMMEDIATE;
        CREATE TABLE submissions_new (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          created_at TEXT NOT NULL,
          contributor_name TEXT NOT NULL,
          contact TEXT NOT NULL DEFAULT '',
          person_id TEXT NOT NULL DEFAULT '',
          person_name TEXT NOT NULL DEFAULT '',
          kind TEXT NOT NULL DEFAULT 'note' CHECK (kind IN ('note', 'correction', 'document', 'photo', 'feedback')),
          note TEXT NOT NULL DEFAULT '',
          file_orig_name TEXT NOT NULL DEFAULT '',
          file_stored_name TEXT NOT NULL DEFAULT '',
          file_mime TEXT NOT NULL DEFAULT '',
          file_size INTEGER NOT NULL DEFAULT 0,
          status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'reviewed', 'merged', 'dismissed')),
          reviewer_note TEXT NOT NULL DEFAULT ''
        );
        INSERT INTO submissions_new SELECT * FROM submissions;
        DROP TABLE submissions;
        ALTER TABLE submissions_new RENAME TO submissions;
        COMMIT;
        "#,
    )?;
    Ok(())
}

impl Store {
    pub fn open(state_dir: &Path) -> Result<Self> {
        fs::create_dir_all(state_dir)?;
        let uploads_dir = state_dir.join("uploads");
        fs::create_dir_all(&uploads_dir)?;
        // Staging uploads dir is group-readable (0750 abtree:abtree) so Bridge can
        // review staged submissions & photos directly while abtree.db stays 0600.
        let _ = fs::set_permissions(&uploads_dir, fs::Permissions::from_mode(0o750));
        let db_path = state_dir.join("abtree.db");
        let db = Connection::open(&db_path)?;
        let _ = fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600));
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;",
        )?;
        db.execute_batch(SCHEMA)?;
        migrate_submissions_kind(&db)?;
        let store = Self { db, uploads_dir };
        let _ = store.prune_expired_sessions();
        if let Ok(subs) = store.list_submissions() {
            for s in &subs {
                let _ = store.write_staging_sidecar(s);
                if !s.file_stored_name.is_empty() {
                    let p = store.uploads_dir.join(&s.file_stored_name);
                    if let Ok(meta) = fs::metadata(&p)
                        && (meta.permissions().mode() & 0o777) != 0o640
                    {
                        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o640));
                    }
                }
            }
        }
        Ok(store)
    }

    fn staging_sidecar_path(&self, id: i64) -> PathBuf {
        self.uploads_dir.join(format!("submission_{id}.json"))
    }

    fn write_staging_sidecar(&self, s: &Submission) -> Result<()> {
        let p = self.staging_sidecar_path(s.id);
        let bytes = serde_json::to_vec_pretty(s).unwrap_or_default();
        if fs::read(&p).ok().as_deref() != Some(bytes.as_slice()) {
            fs::write(&p, bytes)?;
        }
        if let Ok(meta) = fs::metadata(&p)
            && (meta.permissions().mode() & 0o777) != 0o640
        {
            let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o640));
        }
        Ok(())
    }

    pub fn uploads_dir(&self) -> &Path {
        &self.uploads_dir
    }

    pub fn passwords(&self) -> Result<Passwords> {
        let has = |role: Role| -> Result<bool> {
            Ok(self.db.query_row(
                "SELECT EXISTS (SELECT 1 FROM password WHERE role = ?1)",
                [role.as_str()],
                |r| r.get(0),
            )?)
        };
        Ok(Passwords {
            admin: has(Role::Admin)?,
            family: has(Role::Family)?,
        })
    }

    pub fn password_hashes(&self) -> Result<Vec<(Role, String, String)>> {
        let mut q = self.db.prepare("SELECT role, salt, hash FROM password")?;
        let rows: Vec<(String, String, String)> = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .map(|(role, salt, hash)| {
                let r = if role == "admin" {
                    Role::Admin
                } else {
                    Role::Family
                };
                (r, salt, hash)
            })
            .collect())
    }

    fn matches(&self, password: &str) -> Result<Option<Role>> {
        let hashes = self.password_hashes()?;
        Ok(verify_password(&hashes, password))
    }

    /// Sets one role's password and invalidates that role's prior sessions.
    pub fn set_password(&self, role: Role, password: &str) -> Result<()> {
        let password = password.trim();
        if password.chars().count() < 6 {
            return bad("password must be at least 6 characters");
        }
        if password.chars().count() > 200 {
            return bad("password must be at most 200 characters");
        }
        if self.matches(password)?.is_some_and(|r| r != role) {
            return bad("family and admin passwords must differ");
        }
        let salt = random_hex(16);
        let hashed = hash_password(&salt, password);
        self.db.execute(
            "INSERT OR REPLACE INTO password (role, salt, hash) VALUES (?1, ?2, ?3)",
            params![role.as_str(), salt, hashed],
        )?;
        self.db
            .execute("DELETE FROM sessions WHERE role = ?1", [role.as_str()])?;
        Ok(())
    }

    pub fn prune_expired_sessions(&self) -> Result<usize> {
        Ok(self.db.execute(
            "DELETE FROM sessions WHERE made < datetime('now', '-365 days')",
            [],
        )?)
    }

    pub fn create_session(&self, role: Role) -> Result<String> {
        let _ = self.prune_expired_sessions();
        let t = random_hex(24);
        self.db.execute(
            "INSERT INTO sessions (token, role, made) VALUES (?1, ?2, datetime('now'))",
            params![t, role.as_str()],
        )?;
        Ok(t)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn sign_in(&self, password: &str) -> Result<Option<(String, Role)>> {
        let Some(role) = self.matches(password.trim())? else {
            return Ok(None);
        };
        let t = self.create_session(role)?;
        Ok(Some((t, role)))
    }

    pub fn sign_out(&self, session: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM sessions WHERE token = ?1", [session])?;
        Ok(())
    }

    /// Resolves session role. Before an admin password is set, only tailnet
    /// access (`allow_bootstrap = true`) enters as Admin to configure passwords;
    /// public internet access remains locked.
    pub fn role(&self, session: Option<&str>, allow_bootstrap: bool) -> Result<Option<Role>> {
        if !self.passwords()?.admin {
            return Ok(if allow_bootstrap {
                Some(Role::Admin)
            } else {
                None
            });
        }
        let Some(t) = session else {
            return Ok(None);
        };
        let role: Option<String> = self
            .db
            .query_row(
                "SELECT role FROM sessions WHERE token = ?1 AND made >= datetime('now', '-365 days')",
                [t],
                |r| r.get(0),
            )
            .optional()?;
        Ok(role.map(|r| {
            if r == "admin" {
                Role::Admin
            } else {
                Role::Family
            }
        }))
    }

    pub fn add_submission(&self, input: NewSubmission) -> Result<i64> {
        let mut contributor_name = clean_text("your name", &input.contributor_name, 120)?;
        if contributor_name.is_empty() {
            contributor_name = "Family member".to_owned();
        }
        let contact = clean_text("contact", &input.contact, 160)?;
        let person_id = clean_text("person id", &input.person_id, 80)?;
        let person_name = clean_text("person name", &input.person_name, 160)?;
        let note = clean_text("note", &input.note, 10_000)?;
        let kind = match input.kind.trim() {
            "note" | "correction" | "document" | "photo" | "feedback" => {
                input.kind.trim().to_owned()
            }
            _ => "note".to_owned(),
        };
        if note.is_empty() && input.file_stored_name.is_empty() {
            return bad("please enter a note or attach a file");
        }
        self.db.execute(
            "INSERT INTO submissions (
                created_at, contributor_name, contact, person_id, person_name,
                kind, note, file_orig_name, file_stored_name, file_mime, file_size
             ) VALUES (datetime('now'), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                contributor_name,
                contact,
                person_id,
                person_name,
                kind,
                note,
                input.file_orig_name,
                input.file_stored_name,
                input.file_mime,
                input.file_size
            ],
        )?;
        let id = self.db.last_insert_rowid();
        if let Ok(sub) = self.get_submission(id) {
            let _ = self.write_staging_sidecar(&sub);
        }
        Ok(id)
    }

    pub fn list_submissions(&self) -> Result<Vec<Submission>> {
        let mut q = self.db.prepare(
            "SELECT id, created_at, contributor_name, contact, person_id, person_name,
                    kind, note, file_orig_name, file_stored_name, file_mime, file_size,
                    status, reviewer_note
             FROM submissions
             ORDER BY id DESC",
        )?;
        let rows = q
            .query_map([], |r| {
                Ok(Submission {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    contributor_name: r.get(2)?,
                    contact: r.get(3)?,
                    person_id: r.get(4)?,
                    person_name: r.get(5)?,
                    kind: r.get(6)?,
                    note: r.get(7)?,
                    file_orig_name: r.get(8)?,
                    file_stored_name: r.get(9)?,
                    file_mime: r.get(10)?,
                    file_size: r.get(11)?,
                    status: r.get(12)?,
                    reviewer_note: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_submission(&self, id: i64) -> Result<Submission> {
        self.db
            .query_row(
                "SELECT id, created_at, contributor_name, contact, person_id, person_name,
                        kind, note, file_orig_name, file_stored_name, file_mime, file_size,
                        status, reviewer_note
                 FROM submissions WHERE id = ?1",
                [id],
                |r| {
                    Ok(Submission {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                        contributor_name: r.get(2)?,
                        contact: r.get(3)?,
                        person_id: r.get(4)?,
                        person_name: r.get(5)?,
                        kind: r.get(6)?,
                        note: r.get(7)?,
                        file_orig_name: r.get(8)?,
                        file_stored_name: r.get(9)?,
                        file_mime: r.get(10)?,
                        file_size: r.get(11)?,
                        status: r.get(12)?,
                        reviewer_note: r.get(13)?,
                    })
                },
            )
            .optional()?
            .ok_or(Error::Missing)
    }

    /// Enriches a still-pending staged submission with structured context from the
    /// Family Guide chat. Strictly refuses to touch non-pending submissions or change status.
    #[allow(clippy::too_many_arguments)]
    pub fn update_pending_staging(
        &self,
        id: i64,
        contributor_name: Option<&str>,
        contact: Option<&str>,
        person_id: Option<&str>,
        person_name: Option<&str>,
        kind: Option<&str>,
        note: Option<&str>,
    ) -> Result<Submission> {
        let cur = self.get_submission(id)?;
        if cur.status != "pending" {
            return bad("only pending staged submissions can be updated");
        }
        let next_contrib = match contributor_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => clean_text("your name", s, 120)?,
            None => cur.contributor_name,
        };
        let next_contact = match contact.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => clean_text("contact", s, 160)?,
            None => cur.contact,
        };
        let next_pid = match person_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => clean_text("person id", s, 80)?,
            None => cur.person_id,
        };
        let next_pname = match person_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => clean_text("person name", s, 160)?,
            None => cur.person_name,
        };
        let next_kind = match kind.map(str::trim) {
            Some(k @ ("note" | "correction" | "document" | "photo" | "feedback")) => k.to_owned(),
            _ => cur.kind,
        };
        let next_note = match note.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => clean_text("note", s, 10_000)?,
            None => cur.note,
        };
        self.db.execute(
            "UPDATE submissions
             SET contributor_name = ?1, contact = ?2, person_id = ?3,
                 person_name = ?4, kind = ?5, note = ?6
             WHERE id = ?7 AND status = 'pending'",
            params![
                next_contrib,
                next_contact,
                next_pid,
                next_pname,
                next_kind,
                next_note,
                id
            ],
        )?;
        let updated = self.get_submission(id)?;
        let _ = self.write_staging_sidecar(&updated);
        Ok(updated)
    }

    pub fn patch_submission(&self, id: i64, patch: SubmissionPatch) -> Result<Submission> {
        let cur = self.get_submission(id)?;
        let status = match patch.status {
            Some(ref s) => match s.trim() {
                "pending" | "reviewed" | "merged" | "dismissed" => s.trim().to_owned(),
                _ => return bad("invalid status"),
            },
            None => cur.status,
        };
        let reviewer_note = match patch.reviewer_note {
            Some(ref s) => clean_text("reviewer note", s, 4000)?,
            None => cur.reviewer_note,
        };
        self.db.execute(
            "UPDATE submissions SET status = ?1, reviewer_note = ?2 WHERE id = ?3",
            params![status, reviewer_note, id],
        )?;
        let updated = self.get_submission(id)?;
        let _ = self.write_staging_sidecar(&updated);
        Ok(updated)
    }

    pub fn delete_submission(&self, id: i64) -> Result<()> {
        let cur = self.get_submission(id)?;
        self.db
            .execute("DELETE FROM submissions WHERE id = ?1", [id])?;
        let _ = fs::remove_file(self.staging_sidecar_path(id));
        if !cur.file_stored_name.is_empty() {
            let p = self.uploads_dir.join(&cur.file_stored_name);
            let _ = fs::remove_file(p);
        }
        Ok(())
    }

    fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    fn delete_setting(&self, key: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn get_ai_secret(&self) -> Result<(Option<String>, String)> {
        let cred_file_key = || -> Option<String> {
            let path = std::env::var("ABTREE_ANTHROPIC_KEY_FILE")
                .ok()
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var("CREDENTIALS_DIRECTORY")
                        .ok()
                        .map(|d| PathBuf::from(d).join("anthropic-key"))
                })?;
            fs::read_to_string(path)
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        };
        let key = self
            .get_setting("anthropic_api_key")?
            .filter(|k| !k.trim().is_empty())
            .or_else(cred_file_key)
            .or_else(|| {
                std::env::var("ANTHROPIC_API_KEY")
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            });
        let model = self
            .get_setting("anthropic_model")?
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_CLAUDE_MODEL.to_owned());
        Ok((key, model))
    }

    pub fn get_ai_config(&self) -> Result<AiConfig> {
        let (key, model) = self.get_ai_secret()?;
        let (has_key, key_hint) = match key {
            Some(k) => {
                let chars: Vec<char> = k.chars().collect();
                let hint = if chars.len() >= 12 {
                    let head: String = chars[..7].iter().collect();
                    let tail: String = chars[chars.len() - 4..].iter().collect();
                    format!("{head}…{tail}")
                } else {
                    "configured".to_owned()
                };
                (true, hint)
            }
            None => (false, String::new()),
        };
        Ok(AiConfig {
            has_key,
            key_hint,
            model,
        })
    }

    pub fn set_ai_config(
        &self,
        api_key: Option<&str>,
        model: Option<&str>,
        clear_key: bool,
    ) -> Result<AiConfig> {
        if clear_key {
            self.delete_setting("anthropic_api_key")?;
        } else if let Some(raw) = api_key {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                if trimmed.len() > 300 || trimmed.chars().any(char::is_whitespace) {
                    return bad("invalid Anthropic API key format");
                }
                self.set_setting("anthropic_api_key", trimmed)?;
            }
        }
        if let Some(raw_m) = model {
            let trimmed = raw_m.trim();
            if trimmed.is_empty() {
                self.delete_setting("anthropic_model")?;
            } else {
                if trimmed.len() > 100
                    || !trimmed
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                {
                    return bad("invalid model identifier");
                }
                self.set_setting("anthropic_model", trimmed)?;
            }
        }
        self.get_ai_config()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("abtree-test-{}", random_hex(8)));
        let store = Store::open(&dir).expect("open store");
        (store, dir)
    }

    #[test]
    fn bootstrap_locked_public_open_tailnet() {
        let (store, dir) = temp_store();
        assert_eq!(store.role(None, false).unwrap(), None);
        assert_eq!(store.role(None, true).unwrap(), Some(Role::Admin));

        store.set_password(Role::Admin, "adminpass123").unwrap();
        store.set_password(Role::Family, "familypass123").unwrap();
        assert_eq!(store.role(None, true).unwrap(), None);

        let (tok_f, role_f) = store.sign_in("familypass123").unwrap().unwrap();
        assert_eq!(role_f, Role::Family);
        assert_eq!(store.role(Some(&tok_f), false).unwrap(), Some(Role::Family));

        assert!(store.sign_in("wrongpass").unwrap().is_none());
        store.sign_out(&tok_f).unwrap();
        assert_eq!(store.role(Some(&tok_f), false).unwrap(), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn submissions_lifecycle() {
        let (store, dir) = temp_store();
        let stored_file = "sample.txt";
        fs::write(store.uploads_dir().join(stored_file), b"hello").unwrap();

        let id = store
            .add_submission(NewSubmission {
                contributor_name: "Aunt Nancy".into(),
                contact: "nancy@example.com".into(),
                person_id: "q1_martha_f_cleary".into(),
                person_name: "Martha Jane Fralick".into(),
                kind: "document".into(),
                note: "Found her 1961 wedding photo.".into(),
                file_orig_name: "wedding.txt".into(),
                file_stored_name: stored_file.into(),
                file_mime: "text/plain".into(),
                file_size: 5,
            })
            .unwrap();

        let list = store.list_submissions().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, "pending");

        let updated = store
            .patch_submission(
                id,
                SubmissionPatch {
                    status: Some("merged".into()),
                    reviewer_note: Some("Verified date".into()),
                },
            )
            .unwrap();
        assert_eq!(updated.status, "merged");
        assert_eq!(updated.reviewer_note, "Verified date");

        store.delete_submission(id).unwrap();
        assert!(store.list_submissions().unwrap().is_empty());
        assert!(!store.uploads_dir().join(stored_file).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ai_config_roundtrip() {
        let (store, dir) = temp_store();
        let init = store.get_ai_config().unwrap();
        assert!(!init.has_key);
        assert_eq!(init.model, DEFAULT_CLAUDE_MODEL);

        let saved = store
            .set_ai_config(
                Some("sk-ant-api03-testkey1234567890"),
                Some("claude-sonnet-5-5"),
                false,
            )
            .unwrap();
        assert!(saved.has_key);
        assert!(saved.key_hint.starts_with("sk-ant-"));
        assert!(saved.key_hint.ends_with("7890"));
        assert_eq!(saved.model, "claude-sonnet-5-5");

        let cleared = store.set_ai_config(None, None, true).unwrap();
        assert!(!cleared.has_key);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_legacy_submissions_table_to_allow_feedback() {
        let dir = std::env::temp_dir().join(format!("abtree-mig-{}", random_hex(6)));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("abtree.db");
        {
            let db = Connection::open(&db_path).unwrap();
            db.execute_batch(
                r#"
                CREATE TABLE submissions (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  created_at TEXT NOT NULL,
                  contributor_name TEXT NOT NULL,
                  contact TEXT NOT NULL DEFAULT '',
                  person_id TEXT NOT NULL DEFAULT '',
                  person_name TEXT NOT NULL DEFAULT '',
                  kind TEXT NOT NULL DEFAULT 'note' CHECK (kind IN ('note', 'correction', 'document', 'photo')),
                  note TEXT NOT NULL DEFAULT '',
                  file_orig_name TEXT NOT NULL DEFAULT '',
                  file_stored_name TEXT NOT NULL DEFAULT '',
                  file_mime TEXT NOT NULL DEFAULT '',
                  file_size INTEGER NOT NULL DEFAULT 0,
                  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'reviewed', 'merged', 'dismissed')),
                  reviewer_note TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO submissions (created_at, contributor_name, kind, note)
                VALUES ('2026-12-10 00:00:00', 'Aunt Paula', 'note', 'Existing note');
                "#,
            )
            .unwrap();
        }
        let store = Store::open(&dir).unwrap();
        let fb_id = store
            .add_submission(NewSubmission {
                contributor_name: "Uncle Chris".into(),
                contact: String::new(),
                person_id: String::new(),
                person_name: "Site Feedback".into(),
                kind: "feedback".into(),
                note: "Love the fan view!".into(),
                file_orig_name: String::new(),
                file_stored_name: String::new(),
                file_mime: String::new(),
                file_size: 0,
            })
            .unwrap();
        let subs = store.list_submissions().unwrap();
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].id, fb_id);
        assert_eq!(subs[0].kind, "feedback");
        assert_eq!(subs[1].note, "Existing note");
        let _ = fs::remove_dir_all(dir);
    }
}
