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

    let devices = list_render_devices();
    if devices.is_empty() {
        eprintln!(
            "No active playback devices were found; factory initialization succeeded and the Set/Get round-trip was skipped."
        );
        let _ = router.clear_process_routing(pid);
        return;
    }

    let default_before = default_render_device();
    let target = devices
        .iter()
        .find(|device| Some(device.as_str()) != default_before.as_deref())
        .cloned()
        .unwrap_or_else(|| devices[0].clone());

    let previous = router.routed_device(pid).unwrap_or(None);
    router
        .set_process_output_device(pid, &target)
        .unwrap_or_else(|err| {
            panic!("SetPersistedDefaultAudioEndpoint failed for {target}: {err}");
        });

    let routed = router
        .routed_device(pid)
        .expect("GetPersistedDefaultAudioEndpoint")
        .expect("persisted endpoint should be readable after set");
    assert_eq!(
        routed, target,
        "GetPersistedDefaultAudioEndpoint should return the device that was just set"
    );

    let default_after = default_render_device();
    assert_eq!(
        default_before, default_after,
        "routing a process must not change the Windows default playback device"
    );

    router
        .clear_process_routing(pid)
        .expect("clear persisted routing");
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
