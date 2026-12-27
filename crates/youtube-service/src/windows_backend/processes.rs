//! Discover the WebView2 process tree that owns the YouTube player's audio.
//!
//! WebView2 attributes playback to `msedgewebview2.exe`, not the Tauri host.
//! Chromium starts a dedicated utility process with
//! `--utility-sub-type=audio.mojom.AudioService`. All helpers that share a
//! user-data folder share that Audio service. This module therefore:
//!
//! 1. Walks descendants of the current host process
//! 2. Collects the `audio.mojom.AudioService` WebView2 helper in that tree
//! 3. Adds Core Audio session PIDs that belong to the same tree, excluding the host
//!
//! Routing those PIDs leaves unrelated apps, including other WebView2 hosts,
//! on their own persisted endpoints.

use std::collections::{HashMap, HashSet};

use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceCollection,
    IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::com::ComGuard;

const WEBVIEW2_EXE: &str = "msedgewebview2.exe";

/// PIDs that should receive the YouTube player's persisted endpoint.
pub fn discover_player_audio_pids() -> Vec<u32> {
    let host = std::process::id();
    let mut pids = HashSet::new();

    if let Ok(tree) = process_tree() {
        for pid in descendants(host, &tree) {
            if process_image_name(pid)
                .map(|name| name.eq_ignore_ascii_case(WEBVIEW2_EXE))
                .unwrap_or(false)
                && process_command_line(pid)
                    .map(|command| {
                        command
                            .to_ascii_lowercase()
                            .contains("audio.mojom.audioservice")
                    })
                    .unwrap_or(false)
            {
                pids.insert(pid);
            }
        }
        if let Ok(sessions) = audio_session_pids() {
            for pid in sessions {
                // Route WebView2 / audio-session children only. Persisting an
                // endpoint on the Tauri host makes GetDefaultAudioEndpoint
                // report that device as the Windows default for this process.
                // Network, GPU, and renderer helpers reject persisted routing.
                if pid != host && is_descendant(pid, host, &tree) {
                    pids.insert(pid);
                }
            }
        }
    }

    let mut ordered: Vec<u32> = pids.into_iter().collect();
    ordered.sort_unstable();
    ordered
}

/// Snapshot of pid -> parent pid for the current machine.
pub fn process_tree() -> windows::core::Result<HashMap<u32, u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut tree = HashMap::new();
    unsafe {
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                tree.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(tree)
}

fn descendants(root: u32, tree: &HashMap<u32, u32>) -> Vec<u32> {
    tree.keys()
        .copied()
        .filter(|pid| *pid != root && is_descendant(*pid, root, tree))
        .collect()
}

fn is_descendant(pid: u32, root: u32, tree: &HashMap<u32, u32>) -> bool {
    let mut current = pid;
    for _ in 0..32 {
        let Some(parent) = tree.get(&current).copied() else {
            return false;
        };
        if parent == root {
            return true;
        }
        if parent == 0 || parent == current {
            return false;
        }
        current = parent;
    }
    false
}

fn process_command_line(pid: u32) -> Option<String> {
    // ProcessCommandLineInformation = 60. Available on Windows 10 and later.
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process_handle: HANDLE,
            process_information_class: u32,
            process_information: *mut core::ffi::c_void,
            process_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut needed = 0u32;
        let _ = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
        if needed == 0 {
            let _ = CloseHandle(handle);
            return None;
        }
        let mut buffer = vec![0u8; needed as usize];
        let status = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            buffer.as_mut_ptr() as *mut core::ffi::c_void,
            needed,
            &mut needed,
        );
        let _ = CloseHandle(handle);
        if status < 0 {
            return None;
        }
        let unicode = &*(buffer.as_ptr() as *const UnicodeString);
        if unicode.buffer.is_null() || unicode.length == 0 {
            return None;
        }
        let chars = std::slice::from_raw_parts(unicode.buffer, (unicode.length / 2) as usize);
        Some(String::from_utf16_lossy(chars))
    }
}

fn process_image_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 260];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        path.rsplit(['\\', '/']).next().map(ToOwned::to_owned)
    }
}

fn audio_session_pids() -> windows::core::Result<Vec<u32>> {
    let _com = match ComGuard::new() {
        Ok(guard) => guard,
        Err(_) => return Ok(Vec::new()),
    };
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let collection: IMMDeviceCollection =
        unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let count = unsafe { collection.GetCount()? };
    let mut pids = HashSet::new();
    for index in 0..count {
        let device = unsafe { collection.Item(index)? };
        let manager: IAudioSessionManager2 =
            unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)? };
        let sessions = unsafe { manager.GetSessionEnumerator()? };
        let session_count = unsafe { sessions.GetCount()? };
        for session_index in 0..session_count {
            let control = unsafe { sessions.GetSession(session_index)? };
            let control2: IAudioSessionControl2 = control.cast()?;
            if let Ok(pid) = unsafe { control2.GetProcessId() } {
                if pid != 0 {
                    pids.insert(pid);
                }
            }
        }
    }
    Ok(pids.into_iter().collect())
}

#[allow(dead_code)]
fn _unused_handle_import(handle: HANDLE) -> HANDLE {
    handle
}
