//! Deterministic mock capture sources for unit tests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;

use crate::devices::DeviceMonitor;
use crate::error::EngineResult;
use crate::format::{CHANNELS, SAMPLE_RATE};
use crate::ring::RollingBuffer;
use crate::types::{AudioApp, CaptureDevice, CaptureSource, DeviceChange, DeviceFlow};

/// In-memory device and session catalog plus a synthetic capture source.
pub struct MockAudioEngine {
    render: Mutex<Vec<CaptureDevice>>,
    capture: Mutex<Vec<CaptureDevice>>,
    apps: Mutex<Vec<AudioApp>>,
    fill_on_start: bool,
}

impl MockAudioEngine {
    pub fn new() -> Self {
        Self {
            render: Mutex::new(vec![
                CaptureDevice {
                    id: "mock-speakers".into(),
                    name: "Mock Speakers".into(),
                    flow: DeviceFlow::Render,
                    is_default: true,
                    is_available: true,
                },
                CaptureDevice {
                    id: "mock-headset".into(),
                    name: "Mock Headset".into(),
                    flow: DeviceFlow::Render,
                    is_default: false,
                    is_available: true,
                },
            ]),
            capture: Mutex::new(vec![CaptureDevice {
                id: "mock-mic".into(),
                name: "Mock Microphone".into(),
                flow: DeviceFlow::Capture,
                is_default: true,
                is_available: true,
            }]),
            apps: Mutex::new(vec![AudioApp {
                pid: 4242,
                name: "Mock Player".into(),
                exe: "mock-player.exe".into(),
                session_pids: vec![4242, 4243],
            }]),
            fill_on_start: true,
        }
    }

    pub fn without_prefill() -> Self {
        let mut engine = Self::new();
        engine.fill_on_start = false;
        engine
    }

    pub fn list_devices(&self, flow: DeviceFlow) -> Vec<CaptureDevice> {
        match flow {
            DeviceFlow::Render => self.render.lock().clone(),
            DeviceFlow::Capture => self.capture.lock().clone(),
        }
    }

    pub fn list_apps(&self) -> Vec<AudioApp> {
        self.apps.lock().clone()
    }

    pub fn start_capture(
        &self,
        source: &CaptureSource,
        buffer: Arc<RollingBuffer>,
        stop: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    ) -> EngineResult<JoinHandle<()>> {
        match source {
            CaptureSource::Application { pid } => {
                if !self.apps.lock().iter().any(|app| app.pid == *pid) {
                    return Err(crate::EngineError::SourceUnavailable(format!(
                        "process {pid} is not producing audio"
                    )));
                }
            }
            CaptureSource::Microphone { device_id } => {
                if let Some(id) = device_id {
                    if !self
                        .capture
                        .lock()
                        .iter()
                        .any(|device| device.id == *id && device.is_available)
                    {
                        return Err(crate::EngineError::SourceUnavailable(id.clone()));
                    }
                }
            }
            CaptureSource::SystemOutput { device_id, .. } => {
                if let Some(id) = device_id {
                    if !self
                        .render
                        .lock()
                        .iter()
                        .any(|device| device.id == *id && device.is_available)
                    {
                        return Err(crate::EngineError::SourceUnavailable(id.clone()));
                    }
                }
            }
        }

        if self.fill_on_start {
            fill_seconds(&buffer, 1, 0.25);
        }

        let handle = thread::Builder::new()
            .name("mock-audio-capture".into())
            .spawn(move || {
                let mut phase = 0.0f32;
                while !stop.load(Ordering::Acquire) {
                    if !paused.load(Ordering::Acquire) {
                        let mut packet = [0.0f32; 480];
                        for frame in 0..240 {
                            let sample = (phase * std::f32::consts::TAU).sin() * 0.2;
                            packet[frame * 2] = sample;
                            packet[frame * 2 + 1] = sample;
                            phase += 440.0 / SAMPLE_RATE as f32;
                            if phase >= 1.0 {
                                phase -= 1.0;
                            }
                        }
                        buffer.push_samples(&packet);
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            })
            .map_err(|err| crate::EngineError::backend(format!("mock capture thread: {err}")))?;
        Ok(handle)
    }
}

impl Default for MockAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Push `seconds` of a constant stereo tone into `buffer`.
pub fn fill_seconds(buffer: &RollingBuffer, seconds: u32, amplitude: f32) {
    let frames = seconds as usize * SAMPLE_RATE as usize;
    let mut packet = vec![0.0f32; 480 * CHANNELS as usize];
    let mut remaining = frames;
    while remaining > 0 {
        let chunk = remaining.min(480);
        for frame in 0..chunk {
            packet[frame * 2] = amplitude;
            packet[frame * 2 + 1] = -amplitude;
        }
        buffer.push_samples(&packet[..chunk * 2]);
        remaining -= chunk;
    }
}

/// Mock monitor that never emits OS events.
pub struct MockDeviceMonitor;

impl DeviceMonitor for MockDeviceMonitor {
    fn poll_changes(&self) -> Vec<DeviceChange> {
        Vec::new()
    }
}
