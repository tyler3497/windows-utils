//! Group Core Audio sessions by root process / executable.

use std::collections::{HashMap, HashSet};

use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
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

use crate::error::{EngineError, EngineResult};
use crate::sessions::SessionCatalog;
use crate::types::AudioApp;

use super::com::ComGuard;

pub struct WindowsSessionCatalog;

impl WindowsSessionCatalog {
    pub fn new() -> EngineResult<Self> {
        Ok(Self)
    }
}

impl SessionCatalog for WindowsSessionCatalog {
    fn list_apps(&self) -> EngineResult<Vec<AudioApp>> {
        let _com = ComGuard::new()?;
        let tree = process_tree().unwrap_or_default();
        let session_pids = audio_session_pids().unwrap_or_default();
        Ok(group_sessions(&session_pids, &tree))
    }
}

pub fn process_is_running(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

fn group_sessions(session_pids: &[u32], tree: &HashMap<u32, u32>) -> Vec<AudioApp> {
    let mut groups: HashMap<String, AudioApp> = HashMap::new();
    for pid in session_pids {
        let exe = process_image_name(*pid).unwrap_or_else(|| format!("pid-{pid}"));
        let root = root_pid_for_exe(*pid, &exe, tree);
        let key = format!("{}:{}", exe.to_ascii_lowercase(), root);
        let entry = groups.entry(key).or_insert_with(|| AudioApp {
            pid: root,
            name: friendly_app_name(&exe),
            exe: exe.clone(),
            session_pids: Vec::new(),
        });
        if !entry.session_pids.contains(pid) {
            entry.session_pids.push(*pid);
        }
        if *pid == root {
            entry.pid = root;
        }
    }
    let mut apps: Vec<AudioApp> = groups.into_values().collect();
    for app in &mut apps {
        app.session_pids.sort_unstable();
    }
    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    apps
}

fn root_pid_for_exe(pid: u32, exe: &str, tree: &HashMap<u32, u32>) -> u32 {
    let mut current = pid;
    for _ in 0..32 {
        let Some(parent) = tree.get(&current).copied() else {
            return current;
        };
        if parent == 0 || parent == current {
            return current;
        }
        let parent_exe = process_image_name(parent).unwrap_or_default();
        if !parent_exe.eq_ignore_ascii_case(exe) {
            return current;
        }
        current = parent;
    }
    current
}

fn friendly_app_name(exe: &str) -> String {
    exe.strip_suffix(".exe")
        .or_else(|| exe.strip_suffix(".EXE"))
        .unwrap_or(exe)
        .to_string()
}

pub fn process_tree() -> EngineResult<HashMap<u32, u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|err| EngineError::backend(format!("CreateToolhelp32Snapshot failed: {err}")))?;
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

pub fn process_image_name(pid: u32) -> Option<String> {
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

fn audio_session_pids() -> EngineResult<Vec<u32>> {
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|err| EngineError::backend(format!("failed to create IMMDeviceEnumerator: {err}")))?;
    let collection: IMMDeviceCollection =
        unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .map_err(|err| EngineError::backend(format!("EnumAudioEndpoints failed: {err}")))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|err| EngineError::backend(format!("GetCount failed: {err}")))?;
    let mut pids = HashSet::new();
    for index in 0..count {
        let Ok(device) = (unsafe { collection.Item(index) }) else {
            continue;
        };
        let Ok(manager) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) })
        else {
            continue;
        };
        let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
            continue;
        };
        let Ok(session_count) = (unsafe { sessions.GetCount() }) else {
            continue;
        };
        for session_index in 0..session_count {
            let Ok(control) = (unsafe { sessions.GetSession(session_index) }) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if let Ok(pid) = unsafe { control2.GetProcessId() } {
                if pid != 0 {
                    pids.insert(pid);
                }
            }
        }
    }
    Ok(pids.into_iter().collect())
}
