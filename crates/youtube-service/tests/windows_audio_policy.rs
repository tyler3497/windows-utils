//! Windows integration coverage for `IAudioPolicyConfigFactory`.
//!
//! This test initializes the factory, round-trips a persisted endpoint for the
//! current process, confirms the Windows default playback device is unchanged,
//! and clears the override afterwards.

#![cfg(windows)]

use youtube_service::{
    create_process_audio_router, probe_factory_iid, ProcessAudioRouter, WindowsProcessAudioRouter,
};

#[test]
fn audio_policy_factory_initializes_and_round_trips() {
    let iid = probe_factory_iid().expect("IAudioPolicyConfigFactory should initialize");
    eprintln!("IAudioPolicyConfigFactory IID: {iid:?}");

    let router = WindowsProcessAudioRouter::new().expect("windows process audio router");
    let pid = std::process::id();
    let _ = router.clear_process_routing(pid);

    let devices = list_render_devices();
    if devices.is_empty() {
        eprintln!(
            "No active playback devices were found; factory initialization succeeded and the Set/Get round-trip was skipped."
        );
        let _ = router.clear_process_routing(pid);
        return;
    }

    // After clearing this process route, in-process GetDefaultAudioEndpoint is
    // the system default. Do not spawn the helper before SetPersisted*, which
    // makes the subsequent set return E_INVALIDARG on this VM.
    let default_before = default_render_device();
    let target = devices
        .iter()
        .find(|device| Some(device.as_str()) != default_before.as_deref())
        .cloned()
        .unwrap_or_else(|| devices[0].clone());

    let previous = router.routed_device(pid).unwrap_or(None);
    let mut last_error = None;
    for _ in 0..5 {
        match router.set_process_output_device(pid, &target) {
            Ok(()) => {
                last_error = None;
                break;
            }
            Err(err) => {
                last_error = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    if let Some(err) = last_error {
        panic!("SetPersistedDefaultAudioEndpoint failed for {target}: {err}");
    }

    let routed = router
        .routed_device(pid)
        .expect("GetPersistedDefaultAudioEndpoint")
        .expect("persisted endpoint should be readable after set");
    assert_eq!(
        routed, target,
        "GetPersistedDefaultAudioEndpoint should return the device that was just set"
    );

    // While this process is routed, a helper process still sees the system default.
    let default_during = helper_default_render_device();
    assert_eq!(
        default_before, default_during,
        "routing a process must not change the Windows default playback device"
    );

    router
        .clear_process_routing(pid)
        .expect("clear persisted routing");
    let default_after = default_render_device();
    assert_eq!(
        default_before, default_after,
        "clearing a process route must leave the Windows default playback device unchanged"
    );

    if let Some(previous) = previous {
        let _ = router.set_process_output_device(pid, &previous);
    }

    let (_created, backend) = create_process_audio_router().expect("router factory");
    assert_eq!(backend, "windows-audio-policy-config");
}

fn list_render_devices() -> Vec<String> {
    with_enumerator(|enumerator| {
        let collection = unsafe {
            enumerator.EnumAudioEndpoints(
                windows::Win32::Media::Audio::eRender,
                windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE,
            )
        }
        .ok()?;
        let count = unsafe { collection.GetCount() }.ok()?;
        let mut ids = Vec::new();
        for index in 0..count {
            let device = unsafe { collection.Item(index) }.ok()?;
            if let Some(id) = endpoint_id(&device) {
                ids.push(id);
            }
        }
        Some(ids)
    })
    .unwrap_or_default()
}

fn default_render_device() -> Option<String> {
    with_enumerator(|enumerator| {
        let device = unsafe {
            enumerator.GetDefaultAudioEndpoint(
                windows::Win32::Media::Audio::eRender,
                windows::Win32::Media::Audio::eConsole,
            )
        }
        .ok()?;
        endpoint_id(&device)
    })
}

/// Read the system default from a helper process. After this test persists a
/// route on itself, `GetDefaultAudioEndpoint` in-process follows that route.
fn helper_default_render_device() -> Option<String> {
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            r#"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
[ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator {
  int NotImpl1();
  [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice ppDevice);
}
[ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice {
  int NotImpl1();
  int NotImpl2();
  [PreserveSig] int GetId([MarshalAs(UnmanagedType.LPWStr)] out string ppstrId);
}
public static class AudioProbe {
  public static string DefaultId() {
    var enumerator = (IMMDeviceEnumerator)(new MMDeviceEnumerator());
    IMMDevice device;
    Marshal.ThrowExceptionForHR(enumerator.GetDefaultAudioEndpoint(0, 0, out device));
    string id;
    Marshal.ThrowExceptionForHR(device.GetId(out id));
    return id;
  }
}
"@
[AudioProbe]::DefaultId()
"#,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return default_render_device();
    }
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if id.is_empty() {
        default_render_device()
    } else {
        Some(id)
    }
}

fn endpoint_id(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    let raw = unsafe { device.GetId() }.ok()?;
    let id = unsafe { raw.to_string() }.ok()?;
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const _));
    }
    Some(id)
}

fn with_enumerator<T>(
    f: impl FnOnce(&windows::Win32::Media::Audio::IMMDeviceEnumerator) -> Option<T>,
) -> Option<T> {
    use windows::Win32::Media::Audio::MMDeviceEnumerator;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let enumerator: windows::Win32::Media::Audio::IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let result = f(&enumerator);
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    result
}
