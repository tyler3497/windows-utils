//! Host-level global shortcut registry.
//!
//! Each registered shortcut maps to a typed [`ShortcutAction`]. Registration
//! uses `tauri-plugin-global-shortcut` (`RegisterHotKey`) and never installs
//! keyboard hooks. Two actions cannot claim the same combination.

use std::collections::HashMap;

use audio_studio::AudioStudioSettings;
use audio_switcher::AudioSwitcherSettings;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tracing::{info, warn};

use crate::state::{AppState, ShortcutStatus};
use crate::tray;

/// Typed actions dispatched by the global shortcut registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    AudioSwitcherToggle,
    AudioStudioSaveReplay,
}

impl ShortcutAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::AudioSwitcherToggle => "Audio Switcher toggle",
            Self::AudioStudioSaveReplay => "Audio Studio Save Replay",
        }
    }
}

/// In-memory map used for conflict detection and routing. Kept independent of
/// Tauri so unit tests can cover registration without a window.
#[derive(Debug, Default, Clone)]
pub struct ShortcutRegistry {
    by_action: HashMap<ShortcutAction, String>,
}

impl ShortcutRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize(shortcut: &str) -> String {
        shortcut
            .split('+')
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .map(|part| match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => "Ctrl".to_string(),
                "alt" | "option" => "Alt".to_string(),
                "shift" => "Shift".to_string(),
                "win" | "super" | "meta" | "cmd" | "command" => "Win".to_string(),
                other if other.len() == 1 => other.to_ascii_uppercase(),
                other => {
                    let mut chars = other.chars();
                    match chars.next() {
                        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                        None => String::new(),
                    }
                }
            })
            .collect::<Vec<_>>()
            .join("+")
    }

    pub fn action_for(&self, shortcut: &str) -> Option<ShortcutAction> {
        let normalized = Self::normalize(shortcut);
        self.by_action.iter().find_map(|(action, registered)| {
            if registered == &normalized {
                Some(*action)
            } else {
                None
            }
        })
    }

    pub fn conflict_for(&self, action: ShortcutAction, shortcut: &str) -> Option<ShortcutAction> {
        let normalized = Self::normalize(shortcut);
        self.by_action.iter().find_map(|(existing, registered)| {
            if *existing != action && registered == &normalized {
                Some(*existing)
            } else {
                None
            }
        })
    }

    pub fn register(&mut self, action: ShortcutAction, shortcut: &str) -> Result<String, String> {
        let normalized = Self::normalize(shortcut);
        if normalized.is_empty() {
            return Err(
                "Shortcut is empty. Record a key combination or disable the shortcut.".into(),
            );
        }
        if let Some(other) = self.conflict_for(action, &normalized) {
            return Err(format!(
                "Shortcut '{normalized}' is already used by {}.",
                other.label()
            ));
        }
        self.by_action.insert(action, normalized.clone());
        Ok(normalized)
    }

    pub fn unregister(&mut self, action: ShortcutAction) -> Option<String> {
        self.by_action.remove(&action)
    }

    pub fn unregister_all(&mut self) {
        self.by_action.clear();
    }

    pub fn registered_shortcuts(&self) -> Vec<(ShortcutAction, String)> {
        self.by_action
            .iter()
            .map(|(action, shortcut)| (*action, shortcut.clone()))
            .collect()
    }
}

pub fn unregister_all(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.shortcut_registry.lock().unregister_all();
    }
    if let Err(err) = app.global_shortcut().unregister_all() {
        warn!(error = %err, "failed to unregister global shortcuts on exit");
    }
}

pub fn apply_from_settings(app: &AppHandle, settings: &AudioSwitcherSettings) {
    apply_action(
        app,
        ShortcutAction::AudioSwitcherToggle,
        settings.shortcut_enabled,
        &settings.global_shortcut,
    );
}

pub fn apply_audio_studio_from_settings(app: &AppHandle, settings: &AudioStudioSettings) {
    apply_action(
        app,
        ShortcutAction::AudioStudioSaveReplay,
        settings.save_replay_hotkey_enabled,
        &settings.save_replay_hotkey,
    );
}

fn apply_action(app: &AppHandle, action: ShortcutAction, enabled: bool, shortcut_text: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    if let Some(previous) = state.shortcut_registry.lock().unregister(action) {
        if let Ok(parsed) = parse_shortcut(&previous) {
            if let Err(err) = app.global_shortcut().unregister(parsed) {
                warn!(error = %err, shortcut = %previous, "failed to unregister previous shortcut");
            }
        }
    }

    if !enabled {
        set_action_status(app, action, false, None);
        info!(action = action.label(), "global shortcut disabled");
        return;
    }

    {
        let registry = state.shortcut_registry.lock();
        if let Some(other) = registry.conflict_for(action, shortcut_text) {
            let message = format!(
                "Shortcut '{}' is already used by {}.",
                ShortcutRegistry::normalize(shortcut_text),
                other.label()
            );
            drop(registry);
            set_action_status(app, action, false, Some(message));
            return;
        }
    }

    let parsed = match parse_shortcut(shortcut_text) {
        Ok(shortcut) => shortcut,
        Err(message) => {
            set_action_status(app, action, false, Some(message));
            return;
        }
    };

    match app.global_shortcut().register(parsed) {
        Ok(()) => {
            if let Err(message) = state
                .shortcut_registry
                .lock()
                .register(action, shortcut_text)
            {
                let _ = app.global_shortcut().unregister(parsed);
                set_action_status(app, action, false, Some(message));
                return;
            }
            set_action_status(app, action, true, None);
            info!(
                action = action.label(),
                shortcut = %shortcut_text,
                "registered global shortcut"
            );
        }
        Err(err) => {
            let message = format!(
                "Could not register shortcut '{shortcut_text}': {err}. It may already be used by another application."
            );
            set_action_status(app, action, false, Some(message));
        }
    }
}

fn set_action_status(
    app: &AppHandle,
    action: ShortcutAction,
    registered: bool,
    error: Option<String>,
) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    match action {
        ShortcutAction::AudioSwitcherToggle => {
            *state.shortcut_status.lock() = ShortcutStatus {
                registered,
                error: error.clone(),
            };
            if let Some(message) = error {
                state.audio_switcher.record_shortcut_error(message);
            }
        }
        ShortcutAction::AudioStudioSaveReplay => {
            state.audio_studio.set_shortcut_status(registered, error);
        }
    }
}

pub fn handle_shortcut(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    if state != ShortcutState::Pressed {
        return;
    }
    let Some(app_state) = app.try_state::<AppState>() else {
        return;
    };

    let action = {
        let registry = app_state.shortcut_registry.lock();
        registry
            .registered_shortcuts()
            .into_iter()
            .find_map(|(_action, text)| {
                parse_shortcut(&text)
                    .ok()
                    .filter(|parsed| parsed == shortcut)
                    .and_then(|_| registry.action_for(&text))
            })
    };

    match action {
        Some(ShortcutAction::AudioSwitcherToggle) => handle_audio_switcher(app, &app_state),
        Some(ShortcutAction::AudioStudioSaveReplay) => handle_audio_studio_save(app, &app_state),
        None => {
            // Preserve the original single-shortcut behavior if the registry
            // has not been populated yet but the switcher hotkey still fired.
            handle_audio_switcher(app, &app_state);
        }
    }
}

fn handle_audio_switcher(app: &AppHandle, app_state: &AppState) {
    match app_state.audio_switcher.toggle() {
        Ok(_) => {
            emit_switcher_state(app, app_state);
            tray::refresh_tray(app);
        }
        Err(err) => {
            warn!(error = %err, "global shortcut toggle failed");
            app_state
                .audio_switcher
                .record_shortcut_error(format!("Shortcut toggle failed: {err}"));
            emit_switcher_state(app, app_state);
            tray::refresh_tray(app);
        }
    }
}

fn handle_audio_studio_save(app: &AppHandle, app_state: &AppState) {
    match app_state.audio_studio.save_replay() {
        Ok(snapshot) => {
            let _ = app.emit("audio-studio://changed", snapshot.clone());
            let _ = app.emit("audio-studio://saved", snapshot.clone());
            if snapshot.settings.auto_open_editor_on_save {
                if let Some(clip_id) = snapshot.last_saved_clip_id.clone() {
                    let _ = app.emit(
                        "audio-studio://open-editor",
                        serde_json::json!({ "clipId": clip_id }),
                    );
                }
            }
            show_main_window(app);
        }
        Err(err) => {
            warn!(error = %err, "Save Replay hotkey failed");
            if let Ok(mut snapshot) = app_state.audio_studio.snapshot() {
                snapshot.last_error = Some(err.to_string());
                let _ = app.emit("audio-studio://changed", snapshot);
            }
            show_main_window(app);
        }
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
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
        parse_shortcut("Ctrl+Alt+R").unwrap();
    }

    #[test]
    fn rejects_empty_shortcut() {
        assert!(parse_shortcut("").is_err());
        assert!(parse_shortcut("+++").is_err());
    }

    #[test]
    fn registry_detects_conflicts_and_routes_actions() {
        let mut registry = ShortcutRegistry::new();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Alt+A")
            .unwrap();
        let conflict = registry
            .register(ShortcutAction::AudioStudioSaveReplay, "ctrl+alt+a")
            .unwrap_err();
        assert!(conflict.contains("Audio Switcher toggle"));

        registry
            .register(ShortcutAction::AudioStudioSaveReplay, "Ctrl+Alt+R")
            .unwrap();
        assert_eq!(
            registry.action_for("Ctrl+Alt+A"),
            Some(ShortcutAction::AudioSwitcherToggle)
        );
        assert_eq!(
            registry.action_for("ctrl+alt+r"),
            Some(ShortcutAction::AudioStudioSaveReplay)
        );
    }

    #[test]
    fn unregister_releases_shortcut_for_another_action() {
        let mut registry = ShortcutRegistry::new();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Alt+A")
            .unwrap();
        registry.unregister(ShortcutAction::AudioSwitcherToggle);
        registry
            .register(ShortcutAction::AudioStudioSaveReplay, "Ctrl+Alt+A")
            .unwrap();
        assert_eq!(
            registry.action_for("Ctrl+Alt+A"),
            Some(ShortcutAction::AudioStudioSaveReplay)
        );
    }

    #[test]
    fn unregister_all_clears_every_action() {
        let mut registry = ShortcutRegistry::new();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Alt+A")
            .unwrap();
        registry
            .register(ShortcutAction::AudioStudioSaveReplay, "Ctrl+Alt+R")
            .unwrap();
        registry.unregister_all();
        assert!(registry.action_for("Ctrl+Alt+A").is_none());
        assert!(registry.action_for("Ctrl+Alt+R").is_none());
    }

    #[test]
    fn reregistering_same_action_replaces_its_shortcut() {
        let mut registry = ShortcutRegistry::new();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Alt+A")
            .unwrap();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Shift+S")
            .unwrap();
        assert!(registry.action_for("Ctrl+Alt+A").is_none());
        assert_eq!(
            registry.action_for("Ctrl+Shift+S"),
            Some(ShortcutAction::AudioSwitcherToggle)
        );
    }
}
