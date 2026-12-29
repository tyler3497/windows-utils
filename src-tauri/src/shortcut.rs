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
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    AudioSwitcherToggle,
    AudioStudioSaveReplay,
    SoundboardStopAll,
    SoundboardMonitorToggle,
    SoundboardButton { button_id: String },
}

impl ShortcutAction {
    pub fn label(&self) -> String {
        match self {
            Self::AudioSwitcherToggle => "Audio Switcher toggle".into(),
            Self::AudioStudioSaveReplay => "Audio Studio Save Replay".into(),
            Self::SoundboardStopAll => "Soundboard Stop All".into(),
            Self::SoundboardMonitorToggle => "Soundboard monitor on/off".into(),
            Self::SoundboardButton { button_id } => format!("Soundboard button {button_id}"),
        }
    }

    fn is_soundboard(&self) -> bool {
        matches!(
            self,
            Self::SoundboardStopAll | Self::SoundboardMonitorToggle | Self::SoundboardButton { .. }
        )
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
                Some(action.clone())
            } else {
                None
            }
        })
    }

    pub fn conflict_for(&self, action: &ShortcutAction, shortcut: &str) -> Option<ShortcutAction> {
        let normalized = Self::normalize(shortcut);
        self.by_action.iter().find_map(|(existing, registered)| {
            if existing != action && registered == &normalized {
                Some(existing.clone())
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
        if let Some(other) = self.conflict_for(&action, &normalized) {
            return Err(format!(
                "Shortcut '{normalized}' is already used by {}.",
                other.label()
            ));
        }
        self.by_action.insert(action, normalized.clone());
        Ok(normalized)
    }

    pub fn unregister(&mut self, action: &ShortcutAction) -> Option<String> {
        self.by_action.remove(action)
    }

    pub fn unregister_soundboard(&mut self) -> Vec<String> {
        let actions: Vec<ShortcutAction> = self
            .by_action
            .keys()
            .filter(|action| action.is_soundboard())
            .cloned()
            .collect();
        let mut removed = Vec::new();
        for action in actions {
            if let Some(shortcut) = self.by_action.remove(&action) {
                removed.push(shortcut);
            }
        }
        removed
    }

    pub fn unregister_all(&mut self) {
        self.by_action.clear();
    }

    pub fn registered_shortcuts(&self) -> Vec<(ShortcutAction, String)> {
        self.by_action
            .iter()
            .map(|(action, shortcut)| (action.clone(), shortcut.clone()))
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

pub fn apply_soundboard_hotkeys(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    let previous = state.shortcut_registry.lock().unregister_soundboard();
    for shortcut_text in previous {
        if let Ok(parsed) = parse_shortcut(&shortcut_text) {
            if let Err(err) = app.global_shortcut().unregister(parsed) {
                warn!(error = %err, shortcut = %shortcut_text, "failed to unregister soundboard shortcut");
            }
        }
    }

    let settings = match state.audio_studio.library().soundboard_settings() {
        Ok(settings) => settings,
        Err(err) => {
            warn!(error = %err, "failed to load soundboard settings for hotkeys");
            return;
        }
    };
    if let Some(hotkey) = settings
        .stop_all_hotkey
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        match register_action(app, ShortcutAction::SoundboardStopAll, hotkey) {
            Ok(()) => state.audio_studio.set_stop_all_hotkey_error(None),
            Err(message) => state.audio_studio.set_stop_all_hotkey_error(Some(message)),
        }
    } else {
        state.audio_studio.set_stop_all_hotkey_error(None);
    }
    if let Some(hotkey) = settings
        .monitor_hotkey
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        match register_action(app, ShortcutAction::SoundboardMonitorToggle, hotkey) {
            Ok(()) => state.audio_studio.set_monitor_hotkey_error(None),
            Err(message) => state.audio_studio.set_monitor_hotkey_error(Some(message)),
        }
    } else {
        state.audio_studio.set_monitor_hotkey_error(None);
    }

    let buttons = match state.audio_studio.library().list_soundboard_buttons(None) {
        Ok(buttons) => buttons,
        Err(err) => {
            warn!(error = %err, "failed to load soundboard buttons for hotkeys");
            return;
        }
    };
    for button in buttons {
        state.audio_studio.set_button_hotkey_error(&button.id, None);
        let Some(hotkey) = button.hotkey.as_deref().filter(|value| !value.is_empty()) else {
            continue;
        };
        match register_action(
            app,
            ShortcutAction::SoundboardButton {
                button_id: button.id.clone(),
            },
            hotkey,
        ) {
            Ok(()) => {}
            Err(message) => state
                .audio_studio
                .set_button_hotkey_error(&button.id, Some(message)),
        }
    }
}

fn apply_action(app: &AppHandle, action: ShortcutAction, enabled: bool, shortcut_text: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    if let Some(previous) = state.shortcut_registry.lock().unregister(&action) {
        if let Ok(parsed) = parse_shortcut(&previous) {
            if let Err(err) = app.global_shortcut().unregister(parsed) {
                warn!(error = %err, shortcut = %previous, "failed to unregister previous shortcut");
            }
        }
    }

    if !enabled {
        set_action_status(app, &action, false, None);
        info!(action = action.label(), "global shortcut disabled");
        return;
    }

    {
        let registry = state.shortcut_registry.lock();
        if let Some(other) = registry.conflict_for(&action, shortcut_text) {
            let message = format!(
                "Shortcut '{}' is already used by {}.",
                ShortcutRegistry::normalize(shortcut_text),
                other.label()
            );
            drop(registry);
            set_action_status(app, &action, false, Some(message));
            return;
        }
    }

    match register_action(app, action.clone(), shortcut_text) {
        Ok(()) => {
            set_action_status(app, &action, true, None);
            info!(
                action = action.label(),
                shortcut = %shortcut_text,
                "registered global shortcut"
            );
        }
        Err(message) => set_action_status(app, &action, false, Some(message)),
    }
}

fn register_action(
    app: &AppHandle,
    action: ShortcutAction,
    shortcut_text: &str,
) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("Application state is not ready.".into());
    };
    {
        let registry = state.shortcut_registry.lock();
        if let Some(other) = registry.conflict_for(&action, shortcut_text) {
            return Err(format!(
                "Shortcut '{}' is already used by {}.",
                ShortcutRegistry::normalize(shortcut_text),
                other.label()
            ));
        }
    }
    let parsed = parse_shortcut(shortcut_text)?;
    match app.global_shortcut().register(parsed) {
        Ok(()) => {
            if let Err(message) = state
                .shortcut_registry
                .lock()
                .register(action, shortcut_text)
            {
                let _ = app.global_shortcut().unregister(parsed);
                return Err(message);
            }
            Ok(())
        }
        Err(err) => Err(format!(
            "Could not register shortcut '{shortcut_text}': {err}. It may already be used by another application."
        )),
    }
}

fn set_action_status(
    app: &AppHandle,
    action: &ShortcutAction,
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
        ShortcutAction::SoundboardStopAll => {
            state.audio_studio.set_stop_all_hotkey_error(error);
        }
        ShortcutAction::SoundboardMonitorToggle => {
            state.audio_studio.set_monitor_hotkey_error(error);
        }
        ShortcutAction::SoundboardButton { button_id } => {
            state.audio_studio.set_button_hotkey_error(button_id, error);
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
        Some(ShortcutAction::SoundboardStopAll) => handle_soundboard_stop_all(app, &app_state),
        Some(ShortcutAction::SoundboardMonitorToggle) => {
            handle_soundboard_monitor_toggle(app, &app_state)
        }
        Some(ShortcutAction::SoundboardButton { button_id }) => {
            handle_soundboard_button(app, &app_state, &button_id)
        }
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

fn handle_soundboard_monitor_toggle(app: &AppHandle, app_state: &AppState) {
    match app_state.audio_studio.toggle_soundboard_monitor() {
        Ok(state) => {
            let _ = app.emit("audio-studio://soundboard", state);
            crate::tray::refresh_tray(app);
        }
        Err(err) => {
            warn!(error = %err, "soundboard monitor hotkey failed");
        }
    }
}

fn handle_soundboard_stop_all(app: &AppHandle, app_state: &AppState) {
    match app_state.audio_studio.stop_all_soundboard() {
        Ok(state) => {
            let _ = app.emit("audio-studio://soundboard", state);
        }
        Err(err) => {
            warn!(error = %err, "soundboard Stop All hotkey failed");
        }
    }
}

fn handle_soundboard_button(app: &AppHandle, app_state: &AppState, button_id: &str) {
    match app_state.audio_studio.play_soundboard_button(button_id) {
        Ok(state) => {
            let _ = app.emit("audio-studio://soundboard", state);
        }
        Err(err) => {
            warn!(error = %err, button_id, "soundboard button hotkey failed");
            if let Ok(mut snapshot) = app_state.audio_studio.soundboard_state(None) {
                snapshot.last_error = Some(err.to_string());
                let _ = app.emit("audio-studio://soundboard", snapshot);
            }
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
        registry.unregister(&ShortcutAction::AudioSwitcherToggle);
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

    #[test]
    fn soundboard_hotkeys_conflict_with_switcher_replay_and_other_buttons() {
        let mut registry = ShortcutRegistry::new();
        registry
            .register(ShortcutAction::AudioSwitcherToggle, "Ctrl+Alt+A")
            .unwrap();
        registry
            .register(ShortcutAction::AudioStudioSaveReplay, "Ctrl+Alt+R")
            .unwrap();
        registry
            .register(
                ShortcutAction::SoundboardButton {
                    button_id: "btn-1".into(),
                },
                "Ctrl+Alt+1",
            )
            .unwrap();

        let switcher = registry
            .register(ShortcutAction::SoundboardStopAll, "Ctrl+Alt+A")
            .unwrap_err();
        assert!(switcher.contains("Audio Switcher toggle"));

        let replay = registry
            .register(
                ShortcutAction::SoundboardButton {
                    button_id: "btn-2".into(),
                },
                "ctrl+alt+r",
            )
            .unwrap_err();
        assert!(replay.contains("Save Replay"));

        let other_button = registry
            .register(
                ShortcutAction::SoundboardButton {
                    button_id: "btn-2".into(),
                },
                "Ctrl+Alt+1",
            )
            .unwrap_err();
        assert!(other_button.contains("Soundboard button btn-1"));

        registry
            .register(ShortcutAction::SoundboardStopAll, "Ctrl+Alt+0")
            .unwrap();
        registry.unregister(&ShortcutAction::SoundboardButton {
            button_id: "btn-1".into(),
        });
        registry
            .register(
                ShortcutAction::SoundboardButton {
                    button_id: "btn-2".into(),
                },
                "Ctrl+Alt+1",
            )
            .unwrap();
        assert_eq!(
            registry.action_for("Ctrl+Alt+1"),
            Some(ShortcutAction::SoundboardButton {
                button_id: "btn-2".into()
            })
        );
    }
}
