use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use tracing::{info, warn};

use crate::error::{CoreError, CoreResult};
use crate::settings::AppSettingsStore;
use crate::types::AppSettings;

const MIGRATIONS: &[(u32, &str)] = &[
    (
        1,
        r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS module_settings (
            module_id TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (module_id, key)
        );
        "#,
    ),
    (
        2,
        r#"
        CREATE INDEX IF NOT EXISTS idx_module_settings_module
            ON module_settings (module_id);
        "#,
    ),
];

/// SQLite-backed settings database stored in the OS app data directory.
pub struct Database {
    path: PathBuf,
    conn: Mutex<Connection>,
}

impl Database {
    /// Open (or create) the settings database at `path` and apply migrations.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(&path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;

        let db = Self {
            path,
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    /// In-memory database for unit tests.
    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self {
            path: PathBuf::from(":memory:"),
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> CoreResult<u32> {
        let conn = self.conn.lock();
        let version = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0);
        Ok(version as u32)
    }

    pub fn ping(&self) -> CoreResult<()> {
        let conn = self.conn.lock();
        conn.query_row("SELECT 1", [], |_| Ok(()))?;
        Ok(())
    }

    /// Checkpoint the WAL so shutdown does not leave settings only in `-wal`.
    pub fn flush(&self) -> CoreResult<()> {
        let conn = self.conn.lock();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    fn migrate(&self) -> CoreResult<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );",
        )?;

        let current: u32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v as u32)?;

        for (version, sql) in MIGRATIONS {
            if *version <= current {
                continue;
            }

            info!(version, "applying schema migration");
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            if let Err(err) = conn.execute_batch(sql) {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(CoreError::Migration {
                    version: *version,
                    message: err.to_string(),
                });
            }

            let applied_at = chrono::Utc::now().to_rfc3339();
            if let Err(err) = conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![*version as i64, applied_at],
            ) {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(CoreError::Migration {
                    version: *version,
                    message: err.to_string(),
                });
            }

            conn.execute_batch("COMMIT;")?;
        }

        Ok(())
    }

    pub fn load_app_settings(&self) -> CoreResult<AppSettings> {
        let conn = self.conn.lock();
        AppSettingsStore::load(&conn)
    }

    pub fn save_app_settings(&self, settings: &AppSettings) -> CoreResult<()> {
        let conn = self.conn.lock();
        AppSettingsStore::save(&conn, settings)
    }

    pub fn get_module_setting(&self, module_id: &str, key: &str) -> CoreResult<Option<Value>> {
        validate_namespace(module_id, key)?;
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM module_settings WHERE module_id = ?1 AND key = ?2",
                params![module_id, key],
                |row| row.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn set_module_setting(&self, module_id: &str, key: &str, value: &Value) -> CoreResult<()> {
        validate_namespace(module_id, key)?;
        let json = serde_json::to_string(value)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO module_settings (module_id, key, value)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(module_id, key) DO UPDATE SET value = excluded.value",
            params![module_id, key, json],
        )?;
        Ok(())
    }

    pub fn get_module_settings(&self, module_id: &str) -> CoreResult<Value> {
        if module_id.trim().is_empty() {
            return Err(CoreError::InvalidSetting(
                "module id must not be empty".into(),
            ));
        }

        let conn = self.conn.lock();
        let mut stmt =
            conn.prepare("SELECT key, value FROM module_settings WHERE module_id = ?1")?;
        let rows = stmt.query_map(params![module_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;

        let mut map = serde_json::Map::new();
        for row in rows {
            let (key, raw) = row?;
            match serde_json::from_str::<Value>(&raw) {
                Ok(value) => {
                    map.insert(key, value);
                }
                Err(err) => {
                    warn!(module_id, key, error = %err, "skipping corrupt module setting");
                }
            }
        }
        Ok(Value::Object(map))
    }

    pub fn replace_module_settings(&self, module_id: &str, values: &Value) -> CoreResult<()> {
        let object = values.as_object().ok_or_else(|| {
            CoreError::InvalidSetting("module settings payload must be a JSON object".into())
        })?;

        let conn = self.conn.lock();
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let result = (|| -> CoreResult<()> {
            conn.execute(
                "DELETE FROM module_settings WHERE module_id = ?1",
                params![module_id],
            )?;
            for (key, value) in object {
                validate_namespace(module_id, key)?;
                let json = serde_json::to_string(value)?;
                conn.execute(
                    "INSERT INTO module_settings (module_id, key, value) VALUES (?1, ?2, ?3)",
                    params![module_id, key, json],
                )?;
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }
}

fn validate_namespace(module_id: &str, key: &str) -> CoreResult<()> {
    if module_id.trim().is_empty() {
        return Err(CoreError::InvalidSetting(
            "module id must not be empty".into(),
        ));
    }
    if key.trim().is_empty() {
        return Err(CoreError::InvalidSetting(
            "setting key must not be empty".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ThemePreference, UpdateChannel};
    use serde_json::json;

    #[test]
    fn migrations_are_applied_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");

        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);
        db.ping().unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);
    }

    #[test]
    fn app_settings_round_trip_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.db");

        {
            let db = Database::open(&path).unwrap();
            let mut settings = db.load_app_settings().unwrap();
            assert_eq!(settings, AppSettings::default());

            settings.theme = ThemePreference::Dark;
            settings.launch_at_startup = true;
            settings.minimize_to_tray = false;
            settings.start_minimized = true;
            settings.updates.check_on_startup = false;
            settings.updates.auto_download = true;
            settings.updates.channel = UpdateChannel::Preview;
            settings.toggle_favorite("audio-switcher");
            settings.record_recent("youtube-player");
            settings.record_recent("audio-switcher");
            db.save_app_settings(&settings).unwrap();
            db.flush().unwrap();
        }

        let db = Database::open(&path).unwrap();
        let loaded = db.load_app_settings().unwrap();
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert!(loaded.launch_at_startup);
        assert!(!loaded.minimize_to_tray);
        assert!(loaded.start_minimized);
        assert!(!loaded.updates.check_on_startup);
        assert!(loaded.updates.auto_download);
        assert_eq!(loaded.updates.channel, UpdateChannel::Preview);
        assert_eq!(loaded.favorite_modules, vec!["audio-switcher".to_string()]);
        assert_eq!(
            loaded.recent_modules,
            vec!["audio-switcher".to_string(), "youtube-player".to_string()]
        );
    }

    #[test]
    fn favorite_and_recent_modules_are_sanitized() {
        let settings = AppSettings {
            favorite_modules: vec![
                " audio-switcher ".into(),
                "audio-switcher".into(),
                "".into(),
                "youtube-player".into(),
            ],
            recent_modules: (0..12).map(|index| format!("module-{index}")).collect(),
            ..AppSettings::default()
        };
        let sanitized = settings.sanitized();
        assert_eq!(
            sanitized.favorite_modules,
            vec!["audio-switcher".to_string(), "youtube-player".to_string()]
        );
        assert_eq!(sanitized.recent_modules.len(), 8);
        assert_eq!(sanitized.recent_modules[0], "module-0");
    }

    #[test]
    fn module_settings_are_namespaced_json() {
        let db = Database::open_in_memory().unwrap();
        db.set_module_setting("audio-switcher", "deviceA", &json!("speakers"))
            .unwrap();
        db.set_module_setting("youtube-player", "volume", &json!(70))
            .unwrap();

        assert_eq!(
            db.get_module_setting("audio-switcher", "deviceA").unwrap(),
            Some(json!("speakers"))
        );
        assert_eq!(
            db.get_module_setting("youtube-player", "deviceA").unwrap(),
            None
        );

        let audio = db.get_module_settings("audio-switcher").unwrap();
        assert_eq!(audio["deviceA"], json!("speakers"));

        db.replace_module_settings(
            "audio-switcher",
            &json!({
                "deviceA": "headset",
                "deviceB": "speakers",
                "fallbackDevice": null,
                "globalShortcut": "Ctrl+Alt+A"
            }),
        )
        .unwrap();

        let replaced = db.get_module_settings("audio-switcher").unwrap();
        assert_eq!(replaced["deviceA"], json!("headset"));
        assert_eq!(replaced["globalShortcut"], json!("Ctrl+Alt+A"));
        assert_eq!(
            db.get_module_setting("youtube-player", "volume").unwrap(),
            Some(json!(70))
        );
    }

    #[test]
    fn leftover_unregistered_module_settings_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");

        {
            let db = Database::open(&path).unwrap();
            let mut settings = db.load_app_settings().unwrap();
            settings.theme = ThemePreference::Dark;
            settings.toggle_favorite("audio-switcher");
            settings.toggle_favorite("legacy-module");
            settings.record_recent("legacy-module");
            settings.record_recent("youtube-player");
            db.save_app_settings(&settings).unwrap();
            db.replace_module_settings(
                "legacy-module",
                &json!({
                    "hotkeysEnabled": true,
                    "selectedBackend": "windows-uia",
                    "voiceIsolationHotkey": "Ctrl+Alt+F9",
                    "studioHotkey": "Ctrl+Alt+F10"
                }),
            )
            .unwrap();
            db.set_module_setting("audio-switcher", "deviceA", &json!("speakers"))
                .unwrap();
            db.flush().unwrap();
        }

        let db = Database::open(&path).unwrap();
        db.ping().unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);

        let loaded = db.load_app_settings().unwrap();
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert_eq!(
            loaded.favorite_modules,
            vec!["audio-switcher".to_string(), "legacy-module".to_string()]
        );
        assert_eq!(
            loaded.recent_modules,
            vec!["youtube-player".to_string(), "legacy-module".to_string()]
        );

        let leftover = db.get_module_settings("legacy-module").unwrap();
        assert_eq!(leftover["hotkeysEnabled"], json!(true));
        assert_eq!(leftover["selectedBackend"], json!("windows-uia"));
        assert_eq!(
            db.get_module_setting("audio-switcher", "deviceA").unwrap(),
            Some(json!("speakers"))
        );
    }

    #[test]
    fn empty_keys_are_rejected() {
        let db = Database::open_in_memory().unwrap();
        let err = db
            .set_module_setting("", "deviceA", &json!("x"))
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidSetting(_)));
    }
}
