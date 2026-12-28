//! SQLite clip library stored at `audio-library.db`.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use uuid::Uuid;

use crate::edit::EditRecipe;
use crate::engine::{StudioError, StudioResult};
use crate::paths::AudioPaths;
use crate::wav::read_wav_f32;

const MIGRATIONS: &[(u32, &str)] = &[(
    1,
    r#"
    CREATE TABLE IF NOT EXISTS schema_migrations (
        version INTEGER PRIMARY KEY,
        applied_at TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS clips (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        category TEXT NOT NULL DEFAULT '',
        source_kind TEXT NOT NULL,
        source_info TEXT NOT NULL DEFAULT '',
        original_path TEXT NOT NULL,
        rendered_path TEXT,
        duration_seconds REAL NOT NULL,
        sample_rate INTEGER NOT NULL,
        channels INTEGER NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        edit_recipe TEXT NOT NULL
    );

    CREATE INDEX IF NOT EXISTS idx_clips_updated ON clips (updated_at DESC);
    CREATE INDEX IF NOT EXISTS idx_clips_category ON clips (category);
    CREATE INDEX IF NOT EXISTS idx_clips_original ON clips (original_path);
    "#,
)];

/// Persisted clip metadata plus computed missing-file status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub source_kind: String,
    pub source_info: String,
    pub original_path: String,
    pub rendered_path: Option<String>,
    pub duration_seconds: f32,
    pub sample_rate: u32,
    pub channels: u16,
    pub created_at: String,
    pub updated_at: String,
    pub edit_recipe: EditRecipe,
    pub missing: bool,
}

/// Dedicated SQLite library. `settings.db` is never opened here.
pub struct ClipLibrary {
    path: PathBuf,
    conn: Mutex<Connection>,
}

impl ClipLibrary {
    pub fn open(path: impl AsRef<Path>) -> StudioResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| StudioError::Message(err.to_string()))?;
        }
        let conn = Connection::open(&path).map_err(sqlite_err)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(sqlite_err)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(sqlite_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(sqlite_err)?;
        let library = Self {
            path,
            conn: Mutex::new(conn),
        };
        library.migrate()?;
        Ok(library)
    }

    pub fn open_in_memory() -> StudioResult<Self> {
        let conn = Connection::open_in_memory().map_err(sqlite_err)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(sqlite_err)?;
        let library = Self {
            path: PathBuf::from(":memory:"),
            conn: Mutex::new(conn),
        };
        library.migrate()?;
        Ok(library)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn flush(&self) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(sqlite_err)?;
        Ok(())
    }

    fn migrate(&self) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );",
        )
        .map_err(sqlite_err)?;
        let current: u32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|value| value as u32)
            .map_err(sqlite_err)?;
        for (version, sql) in MIGRATIONS {
            if *version <= current {
                continue;
            }
            info!(version, "applying audio library migration");
            conn.execute_batch("BEGIN IMMEDIATE;").map_err(sqlite_err)?;
            if let Err(err) = conn.execute_batch(sql) {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(StudioError::Message(format!(
                    "audio library migration {version} failed: {err}"
                )));
            }
            let applied_at = Utc::now().to_rfc3339();
            if let Err(err) = conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![*version as i64, applied_at],
            ) {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(sqlite_err(err));
            }
            conn.execute_batch("COMMIT;").map_err(sqlite_err)?;
        }
        Ok(())
    }

    pub fn insert(&self, clip: &ClipRecord) -> StudioResult<()> {
        let recipe = serde_json::to_string(&clip.edit_recipe)
            .map_err(|err| StudioError::Message(err.to_string()))?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO clips (
                id, name, description, category, source_kind, source_info,
                original_path, rendered_path, duration_seconds, sample_rate, channels,
                created_at, updated_at, edit_recipe
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                clip.id,
                clip.name,
                clip.description,
                clip.category,
                clip.source_kind,
                clip.source_info,
                clip.original_path,
                clip.rendered_path,
                clip.duration_seconds,
                clip.sample_rate as i64,
                clip.channels as i64,
                clip.created_at,
                clip.updated_at,
                recipe,
            ],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    pub fn update(&self, clip: &ClipRecord) -> StudioResult<()> {
        let recipe = serde_json::to_string(&clip.edit_recipe)
            .map_err(|err| StudioError::Message(err.to_string()))?;
        let conn = self.conn.lock();
        let changed = conn
            .execute(
                "UPDATE clips SET
                    name = ?2, description = ?3, category = ?4, source_kind = ?5, source_info = ?6,
                    original_path = ?7, rendered_path = ?8, duration_seconds = ?9, sample_rate = ?10,
                    channels = ?11, updated_at = ?12, edit_recipe = ?13
                 WHERE id = ?1",
                params![
                    clip.id,
                    clip.name,
                    clip.description,
                    clip.category,
                    clip.source_kind,
                    clip.source_info,
                    clip.original_path,
                    clip.rendered_path,
                    clip.duration_seconds,
                    clip.sample_rate as i64,
                    clip.channels as i64,
                    clip.updated_at,
                    recipe,
                ],
            )
            .map_err(sqlite_err)?;
        if changed == 0 {
            return Err(StudioError::Message(format!(
                "clip {} was not found",
                clip.id
            )));
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> StudioResult<ClipRecord> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, name, description, category, source_kind, source_info, original_path,
                    rendered_path, duration_seconds, sample_rate, channels, created_at, updated_at,
                    edit_recipe
             FROM clips WHERE id = ?1",
            params![id],
            row_to_clip,
        )
        .optional()
        .map_err(sqlite_err)?
        .map(with_missing)
        .ok_or_else(|| StudioError::Message(format!("clip {id} was not found")))
    }

    pub fn list(
        &self,
        query: Option<&str>,
        category: Option<&str>,
    ) -> StudioResult<Vec<ClipRecord>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, description, category, source_kind, source_info, original_path,
                        rendered_path, duration_seconds, sample_rate, channels, created_at, updated_at,
                        edit_recipe
                 FROM clips ORDER BY updated_at DESC",
            )
            .map_err(sqlite_err)?;
        let rows = stmt.query_map([], row_to_clip).map_err(sqlite_err)?;
        let mut clips = Vec::new();
        for row in rows {
            clips.push(with_missing(row.map_err(sqlite_err)?));
        }
        let query = query.map(str::trim).filter(|value| !value.is_empty());
        let category = category.map(str::trim).filter(|value| !value.is_empty());
        clips.retain(|clip| {
            let matches_query = query.is_none_or(|needle| {
                let needle = needle.to_ascii_lowercase();
                clip.name.to_ascii_lowercase().contains(&needle)
                    || clip.description.to_ascii_lowercase().contains(&needle)
                    || clip.source_info.to_ascii_lowercase().contains(&needle)
            });
            let matches_category = category.is_none_or(|value| clip.category == value);
            matches_query && matches_category
        });
        Ok(clips)
    }

    pub fn categories(&self) -> StudioResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT category FROM clips WHERE category != '' ORDER BY category COLLATE NOCASE",
            )
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_err)?;
        let mut categories = Vec::new();
        for row in rows {
            categories.push(row.map_err(sqlite_err)?);
        }
        Ok(categories)
    }

    pub fn delete(&self, id: &str) -> StudioResult<ClipRecord> {
        let clip = self.get(id)?;
        let conn = self.conn.lock();
        conn.execute("DELETE FROM clips WHERE id = ?1", params![id])
            .map_err(sqlite_err)?;
        Ok(clip)
    }

    pub fn original_in_use(&self, original_path: &str, except_id: &str) -> StudioResult<bool> {
        let conn = self.conn.lock();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE original_path = ?1 AND id != ?2",
                params![original_path, except_id],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        Ok(count > 0)
    }

    pub fn find_by_original(&self, original_path: &str) -> StudioResult<Option<ClipRecord>> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, name, description, category, source_kind, source_info, original_path,
                    rendered_path, duration_seconds, sample_rate, channels, created_at, updated_at,
                    edit_recipe
             FROM clips WHERE original_path = ?1 LIMIT 1",
            params![original_path],
            row_to_clip,
        )
        .optional()
        .map_err(sqlite_err)
        .map(|clip| clip.map(with_missing))
    }
}

pub fn new_clip_id() -> String {
    Uuid::new_v4().to_string()
}

pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

/// Index WAV files already sitting in `originals\` from Milestone 1.
pub fn index_existing_originals(library: &ClipLibrary, paths: &AudioPaths) -> StudioResult<usize> {
    let mut indexed = 0usize;
    let Ok(entries) = fs::read_dir(&paths.originals) else {
        return Ok(0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("wav") {
            continue;
        }
        let original_path = path.display().to_string();
        if library.find_by_original(&original_path)?.is_some() {
            continue;
        }
        match clip_from_wav(&path, "replay", "Instant Replay") {
            Ok(clip) => {
                library.insert(&clip)?;
                indexed += 1;
            }
            Err(err) => {
                warn!(path = %original_path, error = %err, "skipping unreadable original WAV");
            }
        }
    }
    Ok(indexed)
}

pub fn clip_from_wav(
    path: &Path,
    source_kind: &str,
    source_info: &str,
) -> StudioResult<ClipRecord> {
    let (sample_rate, channels, samples) = read_wav_f32(path)?;
    let frames = if channels == 0 {
        0
    } else {
        samples.len() / channels as usize
    };
    let duration_seconds = if sample_rate == 0 {
        0.0
    } else {
        frames as f32 / sample_rate as f32
    };
    let filename = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "clip".into());
    let now = now_rfc3339();
    Ok(ClipRecord {
        id: new_clip_id(),
        name: filename,
        description: String::new(),
        category: String::new(),
        source_kind: source_kind.into(),
        source_info: source_info.into(),
        original_path: path.display().to_string(),
        rendered_path: None,
        duration_seconds,
        sample_rate,
        channels,
        created_at: now.clone(),
        updated_at: now,
        edit_recipe: EditRecipe::default(),
        missing: !path.exists(),
    })
}

fn row_to_clip(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipRecord> {
    let recipe_json: String = row.get(13)?;
    let edit_recipe = serde_json::from_str(&recipe_json).unwrap_or_default();
    Ok(ClipRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        category: row.get(3)?,
        source_kind: row.get(4)?,
        source_info: row.get(5)?,
        original_path: row.get(6)?,
        rendered_path: row.get(7)?,
        duration_seconds: row.get(8)?,
        sample_rate: row.get::<_, i64>(9)? as u32,
        channels: row.get::<_, i64>(10)? as u16,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        edit_recipe,
        missing: false,
    })
}

fn with_missing(mut clip: ClipRecord) -> ClipRecord {
    clip.missing = !Path::new(&clip.original_path).exists();
    clip
}

fn sqlite_err(err: rusqlite::Error) -> StudioError {
    StudioError::Message(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::write_wav_f32;

    fn sample_clip(path: &Path) -> ClipRecord {
        write_wav_f32(path, &[0.1, -0.1, 0.2, -0.2]).unwrap();
        clip_from_wav(path, "replay", "test").unwrap()
    }

    #[test]
    fn library_persists_rename_description_category_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        let wav = dir.path().join("clip.wav");
        let id;
        {
            let library = ClipLibrary::open(&db_path).unwrap();
            let mut clip = sample_clip(&wav);
            id = clip.id.clone();
            library.insert(&clip).unwrap();
            clip.name = "Renamed".into();
            clip.description = "A note".into();
            clip.category = "Replays".into();
            clip.updated_at = now_rfc3339();
            library.update(&clip).unwrap();
            library.flush().unwrap();
        }

        let library = ClipLibrary::open(&db_path).unwrap();
        let loaded = library.get(&id).unwrap();
        assert_eq!(loaded.name, "Renamed");
        assert_eq!(loaded.description, "A note");
        assert_eq!(loaded.category, "Replays");
        assert!(!loaded.missing);
        assert_eq!(library.categories().unwrap(), vec!["Replays".to_string()]);
        library.delete(&id).unwrap();
        assert!(library.get(&id).is_err());
        assert!(
            wav.exists(),
            "delete metadata test leaves the file unless asked"
        );
    }

    #[test]
    fn missing_files_keep_metadata_and_surface_status() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("gone.wav");
        let library = ClipLibrary::open(dir.path().join("audio-library.db")).unwrap();
        let clip = sample_clip(&wav);
        let id = clip.id.clone();
        library.insert(&clip).unwrap();
        fs::remove_file(&wav).unwrap();
        let loaded = library.get(&id).unwrap();
        assert!(loaded.missing);
        assert_eq!(loaded.name, clip.name);
        let listed = library.list(None, None).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].missing);
    }
}
