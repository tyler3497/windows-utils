//! Native system tray menu for audio switching and window lifetime.

use audio_switcher::AudioSwitcherSnapshot;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tracing::warn;

use crate::state::AppState;

const TRAY_ID: &str = "windows-utils-tray";
const MENU_SWITCH: &str = "switch-audio";
const MENU_DEVICE_A: &str = "select-device-a";
const MENU_DEVICE_B: &str = "select-device-b";
const MENU_OPEN: &str = "open-app";
const MENU_EXIT: &str = "exit-app";

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("default window icon".into()))?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Windows Utils")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SWITCH => toggle_from_tray(app),
            MENU_DEVICE_A => select_slot(app, Slot::A),
            MENU_DEVICE_B => select_slot(app, Slot::B),
            MENU_OPEN => show_main_window(app),
            MENU_EXIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn remove_tray(app: &AppHandle) {
    if app.remove_tray_by_id(TRAY_ID).is_none() {
        warn!("tray icon was already removed or never created");
    }
}

pub fn refresh_tray(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    match build_menu(app) {
        Ok(menu) => {
            if let Err(err) = tray.set_menu(Some(menu)) {
                warn!(error = %err, "failed to update tray menu");
            }
        }
        Err(err) => warn!(error = %err, "failed to rebuild tray menu"),
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn toggle_from_tray(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    match state.audio_switcher.toggle() {
        Ok(snapshot) => {
            let _ = app.emit("audio-switcher://changed", snapshot);
        }
        Err(err) => {
            warn!(error = %err, "tray audio toggle failed");
            if let Ok(snapshot) = state.audio_switcher.snapshot() {
                let _ = app.emit("audio-switcher://changed", snapshot);
            }
        }
    }
    refresh_tray(app);
}

enum Slot {
    A,
    B,
}

fn select_slot(app: &AppHandle, slot: Slot) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let snapshot = match state.audio_switcher.snapshot() {
        Ok(snapshot) => snapshot,
        Err(err) => {
            warn!(error = %err, "tray could not read audio switcher state");
            return;
        }
    };
    let target = match slot {
        Slot::A => snapshot.settings.device_a.clone(),
        Slot::B => snapshot.settings.device_b.clone(),
    };
    let Some(device_id) = target else {
        warn!("tray selection ignored because the device slot is not configured");
        return;
    };
    match state.audio_switcher.select_device(&device_id) {
        Ok(next) => {
            let _ = app.emit("audio-switcher://changed", next);
        }
        Err(err) => {
            warn!(error = %err, "tray device selection failed");
            if let Ok(next) = state.audio_switcher.snapshot() {
                let _ = app.emit("audio-switcher://changed", next);
            }
        }
    }
    refresh_tray(app);
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let snapshot = app
        .try_state::<AppState>()
        .and_then(|state| state.audio_switcher.snapshot().ok());

    let switch = MenuItem::with_id(app, MENU_SWITCH, "Switch audio output", true, None::<&str>)?;
    let device_a = MenuItem::with_id(
        app,
        MENU_DEVICE_A,
        slot_label("Device A", snapshot.as_ref().map(|state| &state.device_a)),
        snapshot
            .as_ref()
            .and_then(|state| state.device_a.configured_id.as_ref())
            .is_some(),
        None::<&str>,
    )?;
    let device_b = MenuItem::with_id(
        app,
        MENU_DEVICE_B,
        slot_label("Device B", snapshot.as_ref().map(|state| &state.device_b)),
        snapshot
            .as_ref()
            .and_then(|state| state.device_b.configured_id.as_ref())
            .is_some(),
        None::<&str>,
    )?;
    let open = MenuItem::with_id(app, MENU_OPEN, "Open application", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, MENU_EXIT, "Exit application", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;

    Menu::with_items(
        app,
        &[&switch, &device_a, &device_b, &separator, &open, &exit],
    )
}

fn slot_label(prefix: &str, slot: Option<&audio_switcher::DeviceSlot>) -> String {
    let Some(slot) = slot else {
        return format!("{prefix}: not configured");
    };
    let Some(name) = slot.name.as_deref().or(slot.configured_id.as_deref()) else {
        return format!("{prefix}: not configured");
    };
    let status = if slot.is_default {
        "active"
    } else if slot.available {
        "available"
    } else {
        "disconnected"
    };
    format!("{prefix}: {name} ({status})")
}

#[allow(dead_code)]
fn _snapshot_type_check(snapshot: AudioSwitcherSnapshot) -> AudioSwitcherSnapshot {
    snapshot
}
