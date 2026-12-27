use rusqlite::{params, Connection, OptionalExtension};
use tracing::warn;

use crate::error::{CoreError, CoreResult};
use crate::types::{AppSettings, ThemePreference, UpdateChannel, UpdatePreferences};

const KEY_THEME: &str = "theme";
const KEY_LAUNCH_AT_STARTUP: &str = "launchAtStartup";
const KEY_MINIMIZE_TO_TRAY: &str = "minimizeToTray";
const KEY_START_MINIMIZED: &str = "startMinimized";
const KEY_UPDATE_CHECK_ON_STARTUP: &str = "updates.checkOnStartup";
const KEY_UPDATE_AUTO_DOWNLOAD: &str = "updates.autoDownload";
const KEY_UPDATE_CHANNEL: &str = "updates.channel";
const KEY_FAVORITE_MODULES: &str = "favoriteModules";
const KEY_RECENT_MODULES: &str = "recentModules";

/// Load and save the centralized [`AppSettings`] model.
pub struct AppSettingsStore;

impl AppSettingsStore {
    pub fn load(conn: &Connection) -> CoreResult<AppSettings> {
        let defaults = AppSettings::default();
        Ok(AppSettings {
            theme: read_theme(conn)?.unwrap_or(defaults.theme),
            launch_at_startup: read_bool(conn, KEY_LAUNCH_AT_STARTUP)?
                .unwrap_or(defaults.launch_at_startup),
            minimize_to_tray: read_bool(conn, KEY_MINIMIZE_TO_TRAY)?
                .unwrap_or(defaults.minimize_to_tray),
            start_minimized: read_bool(conn, KEY_START_MINIMIZED)?
                .unwrap_or(defaults.start_minimized),
            updates: UpdatePreferences {
                check_on_startup: read_bool(conn, KEY_UPDATE_CHECK_ON_STARTUP)?
                    .unwrap_or(defaults.updates.check_on_startup),
                auto_download: read_bool(conn, KEY_UPDATE_AUTO_DOWNLOAD)?
                    .unwrap_or(defaults.updates.auto_download),
                channel: read_channel(conn)?.unwrap_or(defaults.updates.channel),
            },
            favorite_modules: read_string_list(conn, KEY_FAVORITE_MODULES)?,
            recent_modules: read_string_list(conn, KEY_RECENT_MODULES)?,
        }
        .sanitized())
    }

    pub fn save(conn: &Connection, settings: &AppSettings) -> CoreResult<()> {
        write_value(conn, KEY_THEME, settings.theme.as_str())?;
        write_value(
            conn,
            KEY_LAUNCH_AT_STARTUP,
            bool_str(settings.launch_at_startup),
        )?;
        write_value(
            conn,
            KEY_MINIMIZE_TO_TRAY,
            bool_str(settings.minimize_to_tray),
        )?;
        write_value(
            conn,
            KEY_START_MINIMIZED,
            bool_str(settings.start_minimized),
        )?;
        write_value(
            conn,
            KEY_UPDATE_CHECK_ON_STARTUP,
            bool_str(settings.updates.check_on_startup),
        )?;
        write_value(
            conn,
            KEY_UPDATE_AUTO_DOWNLOAD,
            bool_str(settings.updates.auto_download),
        )?;
        write_value(conn, KEY_UPDATE_CHANNEL, settings.updates.channel.as_str())?;
        let sanitized = settings.clone().sanitized();
        write_value(
            conn,
            KEY_FAVORITE_MODULES,
            &serde_json::to_string(&sanitized.favorite_modules)?,
        )?;
        write_value(
            conn,
            KEY_RECENT_MODULES,
            &serde_json::to_string(&sanitized.recent_modules)?,
        )?;
        Ok(())
    }
}

fn bool_str(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn read_raw(conn: &Connection, key: &str) -> CoreResult<Option<String>> {
    let value = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value)
}

fn write_value(conn: &Connection, key: &str, value: &str) -> CoreResult<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn read_bool(conn: &Connection, key: &str) -> CoreResult<Option<bool>> {
    match read_raw(conn, key)? {
        Some(value) => match value.as_str() {
            "true" | "1" => Ok(Some(true)),
            "false" | "0" => Ok(Some(false)),
            other => Err(CoreError::InvalidSetting(format!(
                "{key} is not a boolean: {other}"
            ))),
        },
        None => Ok(None),
    }
}

fn read_theme(conn: &Connection) -> CoreResult<Option<ThemePreference>> {
    match read_raw(conn, KEY_THEME)? {
        Some(value) => ThemePreference::parse(&value)
            .map(Some)
            .ok_or_else(|| CoreError::InvalidSetting(format!("unknown theme: {value}"))),
        None => Ok(None),
    }
}

fn read_channel(conn: &Connection) -> CoreResult<Option<UpdateChannel>> {
    match read_raw(conn, KEY_UPDATE_CHANNEL)? {
        Some(value) => UpdateChannel::parse(&value)
            .map(Some)
            .ok_or_else(|| CoreError::InvalidSetting(format!("unknown update channel: {value}"))),
        None => Ok(None),
    }
}

fn read_string_list(conn: &Connection, key: &str) -> CoreResult<Vec<String>> {
    match read_raw(conn, key)? {
        Some(value) => match serde_json::from_str::<Vec<String>>(&value) {
            Ok(list) => Ok(list),
            Err(err) => {
                warn!(key, error = %err, "skipping corrupt module id list");
                Ok(Vec::new())
            }
        },
        None => Ok(Vec::new()),
    }
}
