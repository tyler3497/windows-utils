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

const MIGRATIONS: &[(u32, &str)] = &[
    (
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
    ),
    (
        2,
        r#"
    CREATE TABLE IF NOT EXISTS soundboard_pages (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        sort_order INTEGER NOT NULL
    );

    CREATE TABLE IF NOT EXISTS soundboard_buttons (
        id TEXT PRIMARY KEY,
        page_id TEXT NOT NULL,
        name TEXT NOT NULL,
        color TEXT NOT NULL DEFAULT '#0078d4',
        icon TEXT,
        clip_id TEXT NOT NULL,
        hotkey TEXT,
        volume REAL NOT NULL DEFAULT 1.0,
        loop_enabled INTEGER NOT NULL DEFAULT 0,
        overlap_mode TEXT,
        sort_order INTEGER NOT NULL,
        FOREIGN KEY (page_id) REFERENCES soundboard_pages(id) ON DELETE CASCADE
    );

    CREATE TABLE IF NOT EXISTS soundboard_settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        master_volume REAL NOT NULL DEFAULT 1.0,
        overlap_mode TEXT NOT NULL DEFAULT 'allowOverlap',
        output_device_id TEXT,
        stop_all_hotkey TEXT
    );

    CREATE INDEX IF NOT EXISTS idx_soundboard_buttons_page ON soundboard_buttons (page_id, sort_order);
    CREATE INDEX IF NOT EXISTS idx_soundboard_buttons_hotkey ON soundboard_buttons (hotkey);
    CREATE INDEX IF NOT EXISTS idx_soundboard_buttons_clip ON soundboard_buttons (clip_id);

    INSERT OR IGNORE INTO soundboard_settings (id, master_volume, overlap_mode, output_device_id, stop_all_hotkey)
    VALUES (1, 1.0, 'allowOverlap', NULL, NULL);
    "#,
    ),
    (
        3,
        r#"
    CREATE TABLE IF NOT EXISTS mixer_settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        mic_device_id TEXT,
        mic_volume REAL NOT NULL DEFAULT 1.0,
        mic_muted INTEGER NOT NULL DEFAULT 0,
        soundboard_volume REAL NOT NULL DEFAULT 1.0,
        soundboard_muted INTEGER NOT NULL DEFAULT 0,
        master_volume REAL NOT NULL DEFAULT 1.0,
        master_muted INTEGER NOT NULL DEFAULT 0,
        limiter_enabled INTEGER NOT NULL DEFAULT 1,
        monitor_enabled INTEGER NOT NULL DEFAULT 0,
        monitor_device_id TEXT,
        monitor_mode TEXT NOT NULL DEFAULT 'soundboardOnly',
        monitor_volume REAL NOT NULL DEFAULT 1.0
    );

    INSERT OR IGNORE INTO mixer_settings (
        id, mic_device_id, mic_volume, mic_muted, soundboard_volume, soundboard_muted,
        master_volume, master_muted, limiter_enabled, monitor_enabled, monitor_device_id,
        monitor_mode, monitor_volume
    ) VALUES (1, NULL, 1.0, 0, 1.0, 0, 1.0, 0, 1, 0, NULL, 'soundboardOnly', 1.0);
    "#,
    ),
    (
        4,
        r#"
    CREATE TABLE IF NOT EXISTS virtual_mic_settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        enabled INTEGER NOT NULL DEFAULT 0,
        target_device_id TEXT,
        target_device_name TEXT,
        sample_rate TEXT NOT NULL DEFAULT 'matchDevice'
    );

    INSERT OR IGNORE INTO virtual_mic_settings (
        id, enabled, target_device_id, target_device_name, sample_rate
    ) VALUES (1, 0, NULL, NULL, 'matchDevice');
    "#,
    ),
    (
        5,
        r#"
    CREATE TABLE IF NOT EXISTS ui_state (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    INSERT OR IGNORE INTO ui_state (key, value)
    VALUES (
        'compactSoundboardWindow',
        '{"x":null,"y":null,"width":420,"height":560,"visible":false}'
    );
    "#,
    ),
];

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
    #[serde(default)]
    pub rendered_duration_seconds: f32,
}

/// Remembered compact soundboard window geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactSoundboardWindow {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
}

impl Default for CompactSoundboardWindow {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: 420,
            height: 560,
            visible: false,
        }
    }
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
        drop(conn);
        self.ensure_soundboard_defaults()?;
        self.ensure_mixer_defaults()?;
        self.ensure_virtual_mic_defaults()?;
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

    pub fn mixer_settings(&self) -> StudioResult<audio_engine::MixerControls> {
        self.ensure_mixer_defaults()?;
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT mic_device_id, mic_volume, mic_muted, soundboard_volume, soundboard_muted,
                    master_volume, master_muted, limiter_enabled, monitor_enabled, monitor_device_id,
                    monitor_mode, monitor_volume
             FROM mixer_settings WHERE id = 1",
            [],
            |row| {
                Ok(audio_engine::MixerControls {
                    mic_device_id: row.get(0)?,
                    mic_volume: row.get::<_, f64>(1)? as f32,
                    mic_muted: row.get::<_, i64>(2)? != 0,
                    soundboard_volume: row.get::<_, f64>(3)? as f32,
                    soundboard_muted: row.get::<_, i64>(4)? != 0,
                    master_volume: row.get::<_, f64>(5)? as f32,
                    master_muted: row.get::<_, i64>(6)? != 0,
                    limiter_enabled: row.get::<_, i64>(7)? != 0,
                    monitor_enabled: row.get::<_, i64>(8)? != 0,
                    monitor_device_id: row.get(9)?,
                    monitor_mode: row.get(10)?,
                    monitor_volume: row.get::<_, f64>(11)? as f32,
                }
                .sanitized())
            },
        )
        .map_err(sqlite_err)
    }

    pub fn save_mixer_settings(&self, settings: &audio_engine::MixerControls) -> StudioResult<()> {
        let settings = settings.clone().sanitized();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO mixer_settings (
                id, mic_device_id, mic_volume, mic_muted, soundboard_volume, soundboard_muted,
                master_volume, master_muted, limiter_enabled, monitor_enabled, monitor_device_id,
                monitor_mode, monitor_volume
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                mic_device_id = excluded.mic_device_id,
                mic_volume = excluded.mic_volume,
                mic_muted = excluded.mic_muted,
                soundboard_volume = excluded.soundboard_volume,
                soundboard_muted = excluded.soundboard_muted,
                master_volume = excluded.master_volume,
                master_muted = excluded.master_muted,
                limiter_enabled = excluded.limiter_enabled,
                monitor_enabled = excluded.monitor_enabled,
                monitor_device_id = excluded.monitor_device_id,
                monitor_mode = excluded.monitor_mode,
                monitor_volume = excluded.monitor_volume",
            params![
                settings.mic_device_id,
                settings.mic_volume as f64,
                i64::from(settings.mic_muted),
                settings.soundboard_volume as f64,
                i64::from(settings.soundboard_muted),
                settings.master_volume as f64,
                i64::from(settings.master_muted),
                i64::from(settings.limiter_enabled),
                i64::from(settings.monitor_enabled),
                settings.monitor_device_id,
                settings.monitor_mode,
                settings.monitor_volume as f64,
            ],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    pub fn virtual_mic_settings(&self) -> StudioResult<audio_engine::VirtualMicSettings> {
        self.ensure_virtual_mic_defaults()?;
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT enabled, target_device_id, target_device_name, sample_rate
             FROM virtual_mic_settings WHERE id = 1",
            [],
            |row| {
                Ok(audio_engine::VirtualMicSettings {
                    enabled: row.get::<_, i64>(0)? != 0,
                    target_device_id: row.get(1)?,
                    target_device_name: row.get(2)?,
                    sample_rate: row.get(3)?,
                }
                .sanitized())
            },
        )
        .map_err(sqlite_err)
    }

    pub fn save_virtual_mic_settings(
        &self,
        settings: &audio_engine::VirtualMicSettings,
    ) -> StudioResult<()> {
        let settings = settings.clone().sanitized();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO virtual_mic_settings (
                id, enabled, target_device_id, target_device_name, sample_rate
             ) VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                enabled = excluded.enabled,
                target_device_id = excluded.target_device_id,
                target_device_name = excluded.target_device_name,
                sample_rate = excluded.sample_rate",
            params![
                i64::from(settings.enabled),
                settings.target_device_id,
                settings.target_device_name,
                settings.sample_rate,
            ],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    fn ensure_mixer_defaults(&self) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO mixer_settings (
                id, mic_device_id, mic_volume, mic_muted, soundboard_volume, soundboard_muted,
                master_volume, master_muted, limiter_enabled, monitor_enabled, monitor_device_id,
                monitor_mode, monitor_volume
             ) VALUES (1, NULL, 1.0, 0, 1.0, 0, 1.0, 0, 1, 0, NULL, 'soundboardOnly', 1.0)",
            [],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    fn ensure_virtual_mic_defaults(&self) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO virtual_mic_settings (
                id, enabled, target_device_id, target_device_name, sample_rate
             ) VALUES (1, 0, NULL, NULL, 'matchDevice')",
            [],
        )
        .map_err(sqlite_err)?;
        Ok(())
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

    fn ensure_soundboard_defaults(&self) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO soundboard_settings (id, master_volume, overlap_mode, output_device_id, stop_all_hotkey)
             VALUES (1, 1.0, 'allowOverlap', NULL, NULL)",
            [],
        )
        .map_err(sqlite_err)?;
        let pages: i64 = conn
            .query_row("SELECT COUNT(*) FROM soundboard_pages", [], |row| {
                row.get(0)
            })
            .unwrap_or(0);
        if pages == 0 {
            conn.execute(
                "INSERT INTO soundboard_pages (id, name, sort_order) VALUES (?1, ?2, 0)",
                params![new_clip_id(), "Main"],
            )
            .map_err(sqlite_err)?;
        }
        Ok(())
    }

    pub fn soundboard_settings(&self) -> StudioResult<crate::board::SoundboardSettings> {
        self.ensure_soundboard_defaults()?;
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT master_volume, overlap_mode, output_device_id, stop_all_hotkey FROM soundboard_settings WHERE id = 1",
            [],
            |row| {
                Ok(crate::board::SoundboardSettings {
                    master_volume: audio_engine::clamp_soundboard_volume(row.get::<_, f64>(0)? as f32),
                    overlap_mode: row.get(1)?,
                    output_device_id: row.get(2)?,
                    stop_all_hotkey: row.get(3)?,
                })
            },
        )
        .map_err(sqlite_err)
    }

    pub fn save_soundboard_settings(
        &self,
        settings: &crate::board::SoundboardSettings,
    ) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO soundboard_settings (id, master_volume, overlap_mode, output_device_id, stop_all_hotkey)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                master_volume = excluded.master_volume,
                overlap_mode = excluded.overlap_mode,
                output_device_id = excluded.output_device_id,
                stop_all_hotkey = excluded.stop_all_hotkey",
            params![
                settings.master_volume as f64,
                settings.overlap_mode,
                settings.output_device_id,
                settings.stop_all_hotkey,
            ],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    pub fn list_soundboard_pages(&self) -> StudioResult<Vec<crate::board::SoundboardPage>> {
        self.ensure_soundboard_defaults()?;
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, sort_order FROM soundboard_pages ORDER BY sort_order, name")
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(crate::board::SoundboardPage {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    sort_order: row.get::<_, i64>(2)? as i32,
                })
            })
            .map_err(sqlite_err)?;
        let mut pages = Vec::new();
        for row in rows {
            pages.push(row.map_err(sqlite_err)?);
        }
        Ok(pages)
    }

    pub fn insert_soundboard_page(&self, page: &crate::board::SoundboardPage) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO soundboard_pages (id, name, sort_order) VALUES (?1, ?2, ?3)",
            params![page.id, page.name, page.sort_order as i64],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    pub fn update_soundboard_page(&self, page: &crate::board::SoundboardPage) -> StudioResult<()> {
        let conn = self.conn.lock();
        let changed = conn
            .execute(
                "UPDATE soundboard_pages SET name = ?2, sort_order = ?3 WHERE id = ?1",
                params![page.id, page.name, page.sort_order as i64],
            )
            .map_err(sqlite_err)?;
        if changed == 0 {
            return Err(StudioError::Message(format!(
                "soundboard page {} was not found",
                page.id
            )));
        }
        Ok(())
    }

    pub fn delete_soundboard_page(&self, id: &str) -> StudioResult<()> {
        let pages = self.list_soundboard_pages()?;
        if pages.len() <= 1 {
            return Err(StudioError::Message(
                "The last soundboard page cannot be deleted.".into(),
            ));
        }
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM soundboard_buttons WHERE page_id = ?1",
            params![id],
        )
        .map_err(sqlite_err)?;
        let changed = conn
            .execute("DELETE FROM soundboard_pages WHERE id = ?1", params![id])
            .map_err(sqlite_err)?;
        if changed == 0 {
            return Err(StudioError::Message(format!(
                "soundboard page {id} was not found"
            )));
        }
        Ok(())
    }

    pub fn list_soundboard_buttons(
        &self,
        page_id: Option<&str>,
    ) -> StudioResult<Vec<crate::board::SoundboardButton>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, page_id, name, color, icon, clip_id, hotkey, volume, loop_enabled, overlap_mode, sort_order
                 FROM soundboard_buttons
                 ORDER BY sort_order, name",
            )
            .map_err(sqlite_err)?;
        let rows = stmt.query_map([], row_to_button).map_err(sqlite_err)?;
        let mut buttons = Vec::new();
        for row in rows {
            let button = row.map_err(sqlite_err)?;
            if page_id.is_none_or(|id| button.page_id == id) {
                buttons.push(button);
            }
        }
        Ok(buttons)
    }

    pub fn get_soundboard_button(&self, id: &str) -> StudioResult<crate::board::SoundboardButton> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, page_id, name, color, icon, clip_id, hotkey, volume, loop_enabled, overlap_mode, sort_order
             FROM soundboard_buttons WHERE id = ?1",
            params![id],
            row_to_button,
        )
        .optional()
        .map_err(sqlite_err)?
        .ok_or_else(|| StudioError::Message(format!("soundboard button {id} was not found")))
    }

    pub fn insert_soundboard_button(
        &self,
        button: &crate::board::SoundboardButton,
    ) -> StudioResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO soundboard_buttons (
                id, page_id, name, color, icon, clip_id, hotkey, volume, loop_enabled, overlap_mode, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                button.id,
                button.page_id,
                button.name,
                button.color,
                button.icon,
                button.clip_id,
                button.hotkey,
                button.volume as f64,
                if button.loop_enabled { 1 } else { 0 },
                button.overlap_mode,
                button.sort_order as i64,
            ],
        )
        .map_err(sqlite_err)?;
        Ok(())
    }

    pub fn update_soundboard_button(
        &self,
        button: &crate::board::SoundboardButton,
    ) -> StudioResult<()> {
        let conn = self.conn.lock();
        let changed = conn
            .execute(
                "UPDATE soundboard_buttons SET
                    page_id = ?2, name = ?3, color = ?4, icon = ?5, clip_id = ?6, hotkey = ?7,
                    volume = ?8, loop_enabled = ?9, overlap_mode = ?10, sort_order = ?11
                 WHERE id = ?1",
                params![
                    button.id,
                    button.page_id,
                    button.name,
                    button.color,
                    button.icon,
                    button.clip_id,
                    button.hotkey,
                    button.volume as f64,
                    if button.loop_enabled { 1 } else { 0 },
                    button.overlap_mode,
                    button.sort_order as i64,
                ],
            )
            .map_err(sqlite_err)?;
        if changed == 0 {
            return Err(StudioError::Message(format!(
                "soundboard button {} was not found",
                button.id
            )));
        }
        Ok(())
    }

    pub fn delete_soundboard_button(&self, id: &str) -> StudioResult<()> {
        let conn = self.conn.lock();
        let changed = conn
            .execute("DELETE FROM soundboard_buttons WHERE id = ?1", params![id])
            .map_err(sqlite_err)?;
        if changed == 0 {
            return Err(StudioError::Message(format!(
                "soundboard button {id} was not found"
            )));
        }
        Ok(())
    }

    pub fn next_page_sort_order(&self) -> StudioResult<i32> {
        let conn = self.conn.lock();
        let value: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM soundboard_pages",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        Ok(value as i32)
    }

    pub fn next_button_sort_order(&self, page_id: &str) -> StudioResult<i32> {
        let conn = self.conn.lock();
        let value: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM soundboard_buttons WHERE page_id = ?1",
                params![page_id],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        Ok(value as i32)
    }

    pub fn compact_soundboard_window(&self) -> StudioResult<CompactSoundboardWindow> {
        let conn = self.conn.lock();
        let value: Option<String> = conn
            .query_row(
                "SELECT value FROM ui_state WHERE key = 'compactSoundboardWindow'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_err)?;
        Ok(value
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    pub fn save_compact_soundboard_window(
        &self,
        window: &CompactSoundboardWindow,
    ) -> StudioResult<()> {
        let json =
            serde_json::to_string(window).map_err(|err| StudioError::Message(err.to_string()))?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO ui_state (key, value) VALUES ('compactSoundboardWindow', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(sqlite_err)?;
        Ok(())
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
        rendered_duration_seconds: duration_seconds,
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
        rendered_duration_seconds: 0.0,
    })
}

fn with_missing(mut clip: ClipRecord) -> ClipRecord {
    clip.missing = !Path::new(&clip.original_path).exists();
    clip.rendered_duration_seconds =
        crate::edit::rendered_duration_for_recipe(&clip.edit_recipe, clip.duration_seconds);
    clip
}

fn row_to_button(row: &rusqlite::Row<'_>) -> rusqlite::Result<crate::board::SoundboardButton> {
    Ok(crate::board::SoundboardButton {
        id: row.get(0)?,
        page_id: row.get(1)?,
        name: row.get(2)?,
        color: row.get(3)?,
        icon: row.get(4)?,
        clip_id: row.get(5)?,
        hotkey: row.get(6)?,
        volume: audio_engine::clamp_soundboard_volume(row.get::<_, f64>(7)? as f32),
        loop_enabled: row.get::<_, i64>(8)? != 0,
        overlap_mode: row.get(9)?,
        sort_order: row.get::<_, i64>(10)? as i32,
        clip_name: None,
        missing: false,
        hotkey_error: None,
    })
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

    #[test]
    fn migration_two_preserves_clips_and_persists_soundboard() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        let wav = dir.path().join("clip.wav");
        let clip_id;
        {
            let library = ClipLibrary::open(&db_path).unwrap();
            let clip = sample_clip(&wav);
            clip_id = clip.id.clone();
            library.insert(&clip).unwrap();
            let pages = library.list_soundboard_pages().unwrap();
            assert_eq!(pages.len(), 1);
            assert_eq!(pages[0].name, "Main");
            let button = crate::board::SoundboardButton {
                id: new_clip_id(),
                page_id: pages[0].id.clone(),
                name: "Horn".into(),
                color: "#ff5500".into(),
                icon: Some("horn".into()),
                clip_id: clip_id.clone(),
                hotkey: Some("Ctrl+Alt+1".into()),
                volume: 0.8,
                loop_enabled: true,
                overlap_mode: Some("preventDuplicate".into()),
                sort_order: 0,
                clip_name: None,
                missing: false,
                hotkey_error: None,
            };
            library.insert_soundboard_button(&button).unwrap();
            let mut settings = library.soundboard_settings().unwrap();
            settings.master_volume = 0.6;
            settings.overlap_mode = "stopPrevious".into();
            settings.stop_all_hotkey = Some("Ctrl+Alt+0".into());
            library.save_soundboard_settings(&settings).unwrap();
            library.flush().unwrap();
        }

        let library = ClipLibrary::open(&db_path).unwrap();
        let loaded_clip = library.get(&clip_id).unwrap();
        assert_eq!(loaded_clip.name, "clip");
        let buttons = library.list_soundboard_buttons(None).unwrap();
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].name, "Horn");
        assert_eq!(buttons[0].hotkey.as_deref(), Some("Ctrl+Alt+1"));
        assert!(buttons[0].loop_enabled);
        let settings = library.soundboard_settings().unwrap();
        assert!((settings.master_volume - 0.6).abs() < f32::EPSILON);
        assert_eq!(settings.overlap_mode, "stopPrevious");
        library.delete(&clip_id).unwrap();
        let remaining = library.list_soundboard_buttons(None).unwrap();
        assert_eq!(remaining.len(), 1, "buttons survive clip deletion");
    }

    #[test]
    fn migration_three_preserves_library_and_persists_mixer() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        let wav = dir.path().join("clip.wav");
        let clip_id;
        {
            let library = ClipLibrary::open(&db_path).unwrap();
            let clip = sample_clip(&wav);
            clip_id = clip.id.clone();
            library.insert(&clip).unwrap();
            let mut mixer = library.mixer_settings().unwrap();
            mixer.mic_volume = 0.7;
            mixer.mic_muted = true;
            mixer.soundboard_volume = 0.4;
            mixer.master_muted = true;
            mixer.limiter_enabled = false;
            mixer.monitor_enabled = true;
            mixer.monitor_mode = "fullMix".into();
            mixer.monitor_volume = 0.55;
            mixer.mic_device_id = Some("mic-1".into());
            mixer.monitor_device_id = Some("out-1".into());
            library.save_mixer_settings(&mixer).unwrap();
            library.flush().unwrap();
        }

        let library = ClipLibrary::open(&db_path).unwrap();
        assert_eq!(library.get(&clip_id).unwrap().name, "clip");
        assert_eq!(library.list_soundboard_pages().unwrap().len(), 1);
        let mixer = library.mixer_settings().unwrap();
        assert!((mixer.mic_volume - 0.7).abs() < f32::EPSILON);
        assert!(mixer.mic_muted);
        assert!((mixer.soundboard_volume - 0.4).abs() < f32::EPSILON);
        assert!(mixer.master_muted);
        assert!(!mixer.limiter_enabled);
        assert!(mixer.monitor_enabled);
        assert_eq!(mixer.monitor_mode, "fullMix");
        assert!((mixer.monitor_volume - 0.55).abs() < 0.001);
        assert_eq!(mixer.mic_device_id.as_deref(), Some("mic-1"));
        assert_eq!(mixer.monitor_device_id.as_deref(), Some("out-1"));
        library.save_mixer_settings(&mixer).unwrap();
        let again = library.mixer_settings().unwrap();
        assert_eq!(again, mixer);
    }

    #[test]
    fn migration_four_preserves_library_and_persists_virtual_mic() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        let wav = dir.path().join("clip.wav");
        let clip_id;
        {
            let library = ClipLibrary::open(&db_path).unwrap();
            let clip = sample_clip(&wav);
            clip_id = clip.id.clone();
            library.insert(&clip).unwrap();
            let mut mixer = library.mixer_settings().unwrap();
            mixer.mic_volume = 0.8;
            library.save_mixer_settings(&mixer).unwrap();
            let mut virtual_mic = library.virtual_mic_settings().unwrap();
            virtual_mic.enabled = true;
            virtual_mic.target_device_id = Some("cable-in".into());
            virtual_mic.target_device_name = Some("CABLE Input (VB-Audio Virtual Cable)".into());
            virtual_mic.sample_rate = "hz48000".into();
            library.save_virtual_mic_settings(&virtual_mic).unwrap();
            library.flush().unwrap();
        }

        let library = ClipLibrary::open(&db_path).unwrap();
        assert_eq!(library.get(&clip_id).unwrap().name, "clip");
        assert!((library.mixer_settings().unwrap().mic_volume - 0.8).abs() < f32::EPSILON);
        let virtual_mic = library.virtual_mic_settings().unwrap();
        assert!(virtual_mic.enabled);
        assert_eq!(virtual_mic.target_device_id.as_deref(), Some("cable-in"));
        assert_eq!(
            virtual_mic.target_device_name.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );
        assert_eq!(virtual_mic.sample_rate, "hz48000");
        library.save_virtual_mic_settings(&virtual_mic).unwrap();
        let again = library.virtual_mic_settings().unwrap();
        assert_eq!(again, virtual_mic);
    }

    #[test]
    fn migration_five_is_idempotent_and_persists_speed_pitch_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        let wav = dir.path().join("clip.wav");
        let clip_id;
        {
            let library = ClipLibrary::open(&db_path).unwrap();
            let mut clip = sample_clip(&wav);
            clip_id = clip.id.clone();
            clip.edit_recipe.speed = 1.5;
            clip.edit_recipe.preserve_pitch = false;
            clip.edit_recipe.pitch_semitones = -2.0;
            clip.edit_recipe.pitch_cents = 15.0;
            clip.edit_recipe.gain = 0.7;
            library.insert(&clip).unwrap();
            library
                .save_compact_soundboard_window(&CompactSoundboardWindow {
                    x: Some(40),
                    y: Some(80),
                    width: 400,
                    height: 520,
                    visible: true,
                })
                .unwrap();
            library.flush().unwrap();
        }

        let library = ClipLibrary::open(&db_path).unwrap();
        let loaded = library.get(&clip_id).unwrap();
        assert!((loaded.edit_recipe.speed - 1.5).abs() < f32::EPSILON);
        assert!(!loaded.edit_recipe.preserve_pitch);
        assert!((loaded.edit_recipe.pitch_semitones + 2.0).abs() < f32::EPSILON);
        assert!((loaded.edit_recipe.pitch_cents - 15.0).abs() < f32::EPSILON);
        assert!((loaded.edit_recipe.gain - 0.7).abs() < f64::EPSILON);
        let window = library.compact_soundboard_window().unwrap();
        assert_eq!(window.x, Some(40));
        assert_eq!(window.width, 400);
        assert!(window.visible);
        let again = ClipLibrary::open(&db_path).unwrap();
        assert_eq!(again.compact_soundboard_window().unwrap(), window);
        assert_eq!(again.get(&clip_id).unwrap().edit_recipe, loaded.edit_recipe);
    }

    #[test]
    fn migration_four_upgrades_a_milestone_three_database() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("audio-library.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
                 INSERT INTO schema_migrations (version, applied_at) VALUES (1, '2026-01-01T00:00:00Z');
                 INSERT INTO schema_migrations (version, applied_at) VALUES (2, '2026-01-01T00:00:00Z');
                 INSERT INTO schema_migrations (version, applied_at) VALUES (3, '2026-01-01T00:00:00Z');
                 CREATE TABLE clips (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
                    category TEXT NOT NULL DEFAULT '', source_kind TEXT NOT NULL, source_info TEXT NOT NULL DEFAULT '',
                    original_path TEXT NOT NULL, rendered_path TEXT, duration_seconds REAL NOT NULL,
                    sample_rate INTEGER NOT NULL, channels INTEGER NOT NULL, created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL, edit_recipe TEXT NOT NULL
                 );
                 CREATE TABLE soundboard_pages (id TEXT PRIMARY KEY, name TEXT NOT NULL, sort_order INTEGER NOT NULL);
                 CREATE TABLE soundboard_buttons (
                    id TEXT PRIMARY KEY, page_id TEXT NOT NULL, name TEXT NOT NULL, color TEXT NOT NULL DEFAULT '#0078d4',
                    icon TEXT, clip_id TEXT NOT NULL, hotkey TEXT, volume REAL NOT NULL DEFAULT 1.0,
                    loop_enabled INTEGER NOT NULL DEFAULT 0, overlap_mode TEXT, sort_order INTEGER NOT NULL
                 );
                 CREATE TABLE soundboard_settings (
                    id INTEGER PRIMARY KEY CHECK (id = 1), master_volume REAL NOT NULL DEFAULT 1.0,
                    overlap_mode TEXT NOT NULL DEFAULT 'allowOverlap', output_device_id TEXT, stop_all_hotkey TEXT
                 );
                 INSERT INTO soundboard_settings (id, master_volume, overlap_mode) VALUES (1, 1.0, 'allowOverlap');
                 CREATE TABLE mixer_settings (
                    id INTEGER PRIMARY KEY CHECK (id = 1), mic_device_id TEXT, mic_volume REAL NOT NULL DEFAULT 1.0,
                    mic_muted INTEGER NOT NULL DEFAULT 0, soundboard_volume REAL NOT NULL DEFAULT 1.0,
                    soundboard_muted INTEGER NOT NULL DEFAULT 0, master_volume REAL NOT NULL DEFAULT 1.0,
                    master_muted INTEGER NOT NULL DEFAULT 0, limiter_enabled INTEGER NOT NULL DEFAULT 1,
                    monitor_enabled INTEGER NOT NULL DEFAULT 0, monitor_device_id TEXT,
                    monitor_mode TEXT NOT NULL DEFAULT 'soundboardOnly', monitor_volume REAL NOT NULL DEFAULT 1.0
                 );
                 INSERT INTO mixer_settings (id) VALUES (1);",
            )
            .unwrap();
        }
        let library = ClipLibrary::open(&db_path).unwrap();
        let defaults = library.virtual_mic_settings().unwrap();
        assert!(!defaults.enabled);
        assert_eq!(defaults.sample_rate, "matchDevice");
        let again = ClipLibrary::open(&db_path).unwrap();
        assert_eq!(again.virtual_mic_settings().unwrap(), defaults);
    }
}
