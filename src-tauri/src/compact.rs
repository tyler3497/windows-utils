//! Optional always-on-top compact soundboard window.
//!
//! Creating a WebView on Windows deadlocks when `WebviewWindowBuilder::build`
//! runs on the main thread from a synchronous IPC handler or tray callback.
//! Callers must open this window from an async command or a worker thread.
//! The compact webview loads the bundled `index.html` in production; using the
//! configured Vite `devUrl` outside `tauri dev` leaves a blank window.

use audio_studio::CompactSoundboardWindow;
use parking_lot::Mutex;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::warn;

use crate::state::AppState;

pub const COMPACT_LABEL: &str = "compact-soundboard";

static OPEN_LOCK: Mutex<()> = Mutex::new(());

pub fn open_compact_soundboard(app: &AppHandle) -> Result<(), String> {
    let _guard = OPEN_LOCK.lock();
    if let Some(window) = app.get_webview_window(COMPACT_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_always_on_top(true);
        let _ = window.set_focus();
        persist_visible(app, true);
        return Ok(());
    }

    let geometry = app
        .try_state::<AppState>()
        .and_then(|state| {
            state
                .audio_studio
                .library()
                .compact_soundboard_window()
                .ok()
        })
        .unwrap_or_default();

    let url = compact_url(app);
    let mut builder = WebviewWindowBuilder::new(app, COMPACT_LABEL, url)
        .title("Soundboard")
        .inner_size(
            f64::from(geometry.width.max(320)),
            f64::from(geometry.height.max(360)),
        )
        .min_inner_size(320.0, 360.0)
        .resizable(true)
        .always_on_top(true)
        .skip_taskbar(false)
        .focused(true)
        .visible(true)
        .initialization_script("window.__COMPACT_SOUNDBOARD__ = true;")
        .additional_browser_args(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,TrackingPrevention --autoplay-policy=no-user-gesture-required",
        );
    if let (Some(x), Some(y)) = (geometry.x, geometry.y) {
        builder = builder.position(f64::from(x), f64::from(y));
    }
    builder
        .build()
        .map_err(|err| format!("could not open compact soundboard: {err}"))?;
    persist_visible(app, true);
    Ok(())
}

pub fn close_compact_soundboard(app: &AppHandle) {
    persist_geometry(app);
    persist_visible(app, false);
    if let Some(window) = app.get_webview_window(COMPACT_LABEL) {
        let _ = window.close();
    }
}

pub fn persist_geometry(app: &AppHandle) {
    let Some(window) = app.get_webview_window(COMPACT_LABEL) else {
        return;
    };
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let position = window.outer_position().ok();
    let size = window.inner_size().ok();
    let mut geometry = state
        .audio_studio
        .library()
        .compact_soundboard_window()
        .unwrap_or_default();
    if let Some(position) = position {
        geometry.x = Some(position.x);
        geometry.y = Some(position.y);
    }
    if let Some(size) = size {
        geometry.width = size.width.max(320);
        geometry.height = size.height.max(360);
    }
    if let Err(err) = state
        .audio_studio
        .library()
        .save_compact_soundboard_window(&geometry)
    {
        warn!(error = %err, "failed to persist compact soundboard geometry");
    }
}

pub fn mark_compact_closed(app: &AppHandle) {
    persist_geometry(app);
    persist_visible(app, false);
}

pub fn compact_is_open(app: &AppHandle) -> bool {
    app.get_webview_window(COMPACT_LABEL)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

fn persist_visible(app: &AppHandle, visible: bool) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let mut geometry = state
        .audio_studio
        .library()
        .compact_soundboard_window()
        .unwrap_or_default();
    geometry.visible = visible;
    let _ = state
        .audio_studio
        .library()
        .save_compact_soundboard_window(&geometry);
}

fn compact_url(app: &AppHandle) -> WebviewUrl {
    if tauri::is_dev() {
        if let Some(url) = app.config().build.dev_url.clone() {
            let mut dev = url;
            dev.set_query(Some("compactSoundboard=1"));
            return WebviewUrl::External(dev);
        }
    }
    WebviewUrl::App("index.html".into())
}

#[allow(dead_code)]
fn _geometry_type(window: CompactSoundboardWindow) -> CompactSoundboardWindow {
    window
}
