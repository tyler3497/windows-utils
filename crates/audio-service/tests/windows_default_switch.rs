//! Live Windows coverage for default playback-device switching.
//!
//! The test enumerates active render endpoints, switches the default device
//! through `IPolicyConfig`, and confirms `GetDefaultAudioEndpoint` reports the
//! requested device. The original default is restored afterwards.

#![cfg(windows)]

use audio_service::{create_audio_service, AudioService};

#[test]
fn switching_default_playback_device_updates_core_audio() {
    let (service, backend) = create_audio_service().expect("Windows Core Audio backend");
    assert_eq!(backend, "windows-core-audio");

    let devices = service.list_devices().expect("list playback devices");
    if devices.is_empty() {
        eprintln!("No active playback devices were found; COM switching verification was skipped.");
        return;
    }

    let original = service
        .default_playback_device()
        .expect("current default playback device");

    // Even with a single endpoint, SetDefaultEndpoint must succeed and leave
    // GetDefaultAudioEndpoint reporting that same device.
    service
        .set_default_playback_device(&original.id)
        .unwrap_or_else(|err| panic!("re-selecting {} failed: {err}", original.name));
    let same = service
        .default_playback_device()
        .expect("default device after re-select");
    assert_eq!(same.id, original.id);

    if devices.len() < 2 {
        eprintln!(
            "Need at least two playback devices to verify switching; found {}.",
            devices.len()
        );
        return;
    }

    let target = devices
        .iter()
        .find(|device| device.id != original.id)
        .expect("a second playback device");

    service
        .set_default_playback_device(&target.id)
        .unwrap_or_else(|err| panic!("switching to {} failed: {err}", target.name));

    let after = service
        .default_playback_device()
        .expect("default device after switch");
    assert_eq!(
        after.id, target.id,
        "GetDefaultAudioEndpoint should report the device that was just selected"
    );

    service
        .set_default_playback_device(&original.id)
        .unwrap_or_else(|err| panic!("restoring {} failed: {err}", original.name));
    let restored = service
        .default_playback_device()
        .expect("default device after restore");
    assert_eq!(restored.id, original.id);

    let _ = service as std::sync::Arc<dyn AudioService>;
}
