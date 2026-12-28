//! Detect Discord desktop processes, top-level windows, and local IPC pipes.

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, MAX_PATH};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible,
};

use crate::automation::DiscordDetector;
use crate::types::{DiscordDetection, DiscordProcessInfo, DiscordWindowInfo};
use crate::windows_backend::rpc::discover_ipc_pipes;

const DISCORD_EXES: &[&str] = &["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe"];

/// Windows detector for Discord Stable, PTB, and Canary.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsDiscordDetector;

impl DiscordDetector for WindowsDiscordDetector {
    fn detect(&self) -> DiscordDetection {
        detect_discord()
    }
}

pub fn detect_discord() -> DiscordDetection {
    let processes = list_discord_processes();
    let pids: HashSet<u32> = processes.iter().map(|process| process.pid).collect();
    let windows = list_discord_windows(&pids);
    let ipc_pipes = discover_ipc_pipes();
    DiscordDetection {
        detected: !processes.is_empty(),
        processes,
        windows,
        ipc_pipes,
    }
}

fn list_discord_processes() -> Vec<DiscordProcessInfo> {
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(handle) => handle,
        Err(_) => return Vec::new(),
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while ok {
        let exe_name = utf16_to_string(&entry.szExeFile);
        if DISCORD_EXES
            .iter()
            .any(|name| exe_name.eq_ignore_ascii_case(name))
        {
            processes.push(DiscordProcessInfo {
                pid: entry.th32ProcessID,
                exe_name,
                image_path: process_image_path(entry.th32ProcessID),
            });
        }
        ok = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    processes.sort_by_key(|process| process.pid);
    processes
}

fn process_image_path(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; MAX_PATH as usize];
    let mut size = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.ok()?;
    Some(String::from_utf16_lossy(&buffer[..size as usize]))
}

struct EnumState {
    pids: HashSet<u32>,
    foreground: HWND,
    windows: Vec<DiscordWindowInfo>,
}

fn list_discord_windows(pids: &HashSet<u32>) -> Vec<DiscordWindowInfo> {
    if pids.is_empty() {
        return Vec::new();
    }
    let mut state = EnumState {
        pids: pids.clone(),
        foreground: unsafe { GetForegroundWindow() },
        windows: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut state as *mut EnumState as isize),
        );
    }
    state.windows
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumState);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if !state.pids.contains(&pid) {
        return BOOL(1);
    }

    let title = window_text(hwnd);
    let class_name = class_name(hwnd);
    let visible = IsWindowVisible(hwnd).as_bool();
    let minimized = IsIconic(hwnd).as_bool();
    if title.is_empty() && !visible {
        return BOOL(1);
    }

    state.windows.push(DiscordWindowInfo {
        hwnd: hwnd.0 as u64,
        pid,
        title,
        class_name,
        visible,
        minimized,
        foreground: hwnd == state.foreground,
    });
    BOOL(1)
}

pub fn window_text(hwnd: HWND) -> String {
    let mut buffer = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn utf16_to_string(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|ch| *ch == 0)
        .unwrap_or(buffer.len());
    OsString::from_wide(&buffer[..len])
        .to_string_lossy()
        .into_owned()
}

#[allow(dead_code)]
fn _keep_handle_type(_: HANDLE) {}
