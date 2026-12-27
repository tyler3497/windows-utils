//! Global shortcut registration for the audio switcher toggle.

use audio_switcher::AudioSwitcherSettings;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tracing::{info, warn};

use crate::state::{AppState, ShortcutStatus};
use crate::tray;

pub fn unregister_all(app: &AppHandle) {
    if let Err(err) = app.global_shortcut().unregister_all() {
        warn!(error = %err, "failed to unregister global shortcuts on exit");
    }
}

pub fn apply_from_settings(app: &AppHandle, settings: &AudioSwitcherSettings) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    if let Err(err) = app.global_shortcut().unregister_all() {
        warn!(error = %err, "failed to clear previous global shortcuts");
    }

    if !settings.shortcut_enabled {
        *state.shortcut_status.lock() = ShortcutStatus {
            registered: false,
            error: None,
        };
        info!("audio switcher global shortcut disabled");
        return;
    }

    let parsed = match parse_shortcut(&settings.global_shortcut) {
        Ok(shortcut) => shortcut,
        Err(message) => {
            *state.shortcut_status.lock() = ShortcutStatus {
                registered: false,
                error: Some(message.clone()),
            };
            state.audio_switcher.record_shortcut_error(message);
            return;
        }
    };

    match app.global_shortcut().register(parsed) {
        Ok(()) => {
            *state.shortcut_status.lock() = ShortcutStatus {
                registered: true,
                error: None,
            };
            info!(shortcut = %settings.global_shortcut, "registered audio switcher shortcut");
        }
        Err(err) => {
            let message = format!(
                "Could not register shortcut '{}': {err}. It may already be used by another application.",
                settings.global_shortcut
            );
            *state.shortcut_status.lock() = ShortcutStatus {
                registered: false,
                error: Some(message.clone()),
            };
            state.audio_switcher.record_shortcut_error(message);
        }
    }
}

pub fn handle_shortcut(app: &AppHandle, _shortcut: &Shortcut, state: ShortcutState) {
    if state != ShortcutState::Pressed {
        return;
    }
    let Some(app_state) = app.try_state::<AppState>() else {
        return;
    };
    match app_state.audio_switcher.toggle() {
        Ok(_) => {
            emit_switcher_state(app, &app_state);
            tray::refresh_tray(app);
        }
        Err(err) => {
            warn!(error = %err, "global shortcut toggle failed");
            app_state
                .audio_switcher
                .record_shortcut_error(format!("Shortcut toggle failed: {err}"));
            emit_switcher_state(app, &app_state);
            tray::refresh_tray(app);
        }
    }
}

fn emit_switcher_state(app: &AppHandle, state: &AppState) {
    if let Ok(snapshot) = state.audio_switcher.snapshot() {
        let status = state.shortcut_status.lock().clone();
        let payload = serde_json::json!({
            "devices": snapshot.devices,
            "currentDevice": snapshot.current_device,
            "deviceA": snapshot.device_a,
            "deviceB": snapshot.device_b,
            "fallback": snapshot.fallback,
            "settings": snapshot.settings,
            "lastError": snapshot.last_error,
            "shortcutRegistered": status.registered,
            "shortcutError": status.error,
        });
        let _ = app.emit("audio-switcher://changed", payload);
    }
}

/// Parse UI strings such as `Ctrl+Alt+A` into a Tauri shortcut.
pub fn parse_shortcut(input: &str) -> Result<Shortcut, String> {
    let normalized = input
        .split('+')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => "ctrl".to_string(),
            "alt" | "option" => "alt".to_string(),
            "shift" => "shift".to_string(),
            "win" | "super" | "meta" | "cmd" | "command" => "super".to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+");

    if normalized.is_empty() {
        return Err("Shortcut is empty. Record a key combination or disable the shortcut.".into());
    }

    normalized
        .parse::<Shortcut>()
        .map_err(|err| format!("'{input}' is not a valid shortcut: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_shortcut() {
        parse_shortcut("Ctrl+Alt+A").unwrap();
        parse_shortcut("ctrl+alt+a").unwrap();
    }

    #[test]
    fn rejects_empty_shortcut() {
        assert!(parse_shortcut("").is_err());
        assert!(parse_shortcut("+++").is_err());
    }
}
