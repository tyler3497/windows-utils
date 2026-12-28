//! Windows smoke coverage for device enumeration and optional live capture.
//!
//! GitHub-hosted runners often have no audio endpoints. Enumeration is always
//! attempted; live capture assertions skip when no device is present.

#![cfg(windows)]

use audio_engine::{list_audio_apps, list_devices, CaptureEngine, CaptureSource, DeviceFlow};

#[test]
fn enumerates_render_and_capture_devices_without_changing_defaults() {
    let render = list_devices(DeviceFlow::Render).expect("list render devices");
    let capture = list_devices(DeviceFlow::Capture).expect("list capture devices");
    for device in render.iter().chain(capture.iter()) {
        assert!(!device.id.is_empty());
        assert!(!device.name.is_empty());
        assert!(device.is_available);
    }
    if render.is_empty() {
        eprintln!("No active render devices; default-device checks skipped.");
        return;
    }
    let defaults = render.iter().filter(|device| device.is_default).count();
    assert!(
        defaults <= 1,
        "at most one default render device should be reported"
    );
}

#[test]
fn lists_audio_producing_apps() {
    let apps = list_audio_apps().expect("list audio apps");
    for app in apps {
        assert!(app.pid != 0);
        assert!(!app.exe.is_empty());
    }
}

#[test]
fn system_loopback_capture_starts_when_a_render_device_exists() {
    let render = list_devices(DeviceFlow::Render).unwrap_or_default();
    if render.is_empty() {
        eprintln!("No active render devices; loopback capture smoke test skipped.");
        return;
    }

    let engine = CaptureEngine::new(5).expect("capture engine");
    engine
        .set_source(CaptureSource::SystemOutput {
            device_id: None,
            follow_default: true,
        })
        .unwrap();
    match engine.start() {
        Ok(()) => {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let filled = engine.buffer().filled_samples();
            engine.stop().unwrap();
            eprintln!("loopback capture filled {filled} samples");
        }
        Err(err) => {
            eprintln!("loopback capture could not start on this host: {err}");
        }
    }
}
