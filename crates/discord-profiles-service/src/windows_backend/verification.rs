//! Foreground-window and keyboard-focus safety monitor.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

use crate::automation::SafetyMonitor;
use crate::types::{DiscordDetection, ForegroundSnapshot};
use crate::windows_backend::detection::window_text;

/// Captures the active foreground window, process, title, and keyboard focus.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsSafetyMonitor;

impl SafetyMonitor for WindowsSafetyMonitor {
    fn capture(&self, detection: &DiscordDetection) -> ForegroundSnapshot {
        capture_foreground(detection)
    }
}

pub fn capture_foreground(detection: &DiscordDetection) -> ForegroundSnapshot {
    let hwnd = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    if !hwnd.0.is_null() {
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
    }
    let title = if hwnd.0.is_null() {
        None
    } else {
        let text = window_text(hwnd);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    };

    let keyboard_focus_hwnd = keyboard_focus();
    let hwnd_value = hwnd.0 as u64;
    let discord_hwnds: Vec<u64> = detection.windows.iter().map(|window| window.hwnd).collect();
    let discord_window_foreground = discord_hwnds.contains(&hwnd_value);
    let discord_window_activated = discord_window_foreground
        || detection
            .windows
            .iter()
            .any(|window| window.foreground || window.hwnd == keyboard_focus_hwnd);

    ForegroundSnapshot {
        hwnd: hwnd_value,
        pid,
        title,
        keyboard_focus_hwnd,
        discord_window_foreground,
        discord_window_activated,
    }
}

fn keyboard_focus() -> u64 {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GetGUIThreadInfo(0, &mut info) };
    if ok.is_ok() {
        info.hwndFocus.0 as u64
    } else {
        0
    }
}

#[allow(dead_code)]
fn hwnd_from_u64(value: u64) -> HWND {
    HWND(value as *mut core::ffi::c_void)
}
