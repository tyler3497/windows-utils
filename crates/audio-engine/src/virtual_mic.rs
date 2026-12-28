//! Virtual microphone render path.
//!
//! Mixed 48 kHz stereo frames are pulled from [`MixedOutputTap`], held in a
//! bounded [`DriftBuffer`], converted to the cable endpoint mix format, and
//! written with WASAPI shared-mode render. The audio loop does not allocate,
//! take blocking locks, or touch disk. Windows default devices are never changed.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::cable::{
    detect_virtual_cables, manual_capture_hint, EndpointDescriptor, VirtualCableMatch,
};
use crate::drift::DriftBuffer;
use crate::error::{EngineError, EngineResult};
use crate::format::{LinearResampler, CHANNELS, SAMPLE_RATE};
use crate::mixer::{ChannelMeter, MixerShared};
use crate::playback::{write_frames_as_device, PlaybackDeviceFormat};
use crate::sink::{MixerSink, MixerSinkFormat};
use crate::types::{CaptureDevice, DeviceFlow};

const METER_INTERVAL_MS: u64 = 33;
const BACKOFF_START_MS: u64 = 200;
const BACKOFF_MAX_MS: u64 = 4_000;

/// Virtual microphone connection status shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VirtualMicStatus {
    NotInstalled,
    InstalledNotConnected,
    ConnectedStreaming,
    DeviceDisconnected,
    Error,
}

impl VirtualMicStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotInstalled => "notInstalled",
            Self::InstalledNotConnected => "installedNotConnected",
            Self::ConnectedStreaming => "connectedStreaming",
            Self::DeviceDisconnected => "deviceDisconnected",
            Self::Error => "error",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "Not Installed",
            Self::InstalledNotConnected => "Installed but Not Connected",
            Self::ConnectedStreaming => "Connected & Streaming",
            Self::DeviceDisconnected => "Device Disconnected",
            Self::Error => "Error",
        }
    }

    fn as_u32(self) -> u32 {
        match self {
            Self::NotInstalled => 0,
            Self::InstalledNotConnected => 1,
            Self::ConnectedStreaming => 2,
            Self::DeviceDisconnected => 3,
            Self::Error => 4,
        }
    }

    fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::InstalledNotConnected,
            2 => Self::ConnectedStreaming,
            3 => Self::DeviceDisconnected,
            4 => Self::Error,
            _ => Self::NotInstalled,
        }
    }
}

/// Output sample-rate preference. The cable's own format is set in Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SampleRatePreference {
    #[default]
    MatchDevice,
    Hz44100,
    Hz48000,
}

impl SampleRatePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MatchDevice => "matchDevice",
            Self::Hz44100 => "hz44100",
            Self::Hz48000 => "hz48000",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "hz44100" | "44100" | "44.1" => Self::Hz44100,
            "hz48000" | "48000" | "48" => Self::Hz48000,
            _ => Self::MatchDevice,
        }
    }

    pub fn requested_hz(self) -> Option<u32> {
        match self {
            Self::MatchDevice => None,
            Self::Hz44100 => Some(44_100),
            Self::Hz48000 => Some(48_000),
        }
    }
}

/// Persisted virtual microphone settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualMicSettings {
    pub enabled: bool,
    pub target_device_id: Option<String>,
    pub target_device_name: Option<String>,
    pub sample_rate: String,
}

impl Default for VirtualMicSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            target_device_id: None,
            target_device_name: None,
            sample_rate: SampleRatePreference::MatchDevice.as_str().into(),
        }
    }
}

impl VirtualMicSettings {
    pub fn sanitized(mut self) -> Self {
        self.sample_rate = SampleRatePreference::parse(&self.sample_rate)
            .as_str()
            .into();
        if self
            .target_device_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            self.target_device_id = None;
        }
        if self
            .target_device_name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            self.target_device_name = None;
        }
        self
    }

    pub fn preference(&self) -> SampleRatePreference {
        SampleRatePreference::parse(&self.sample_rate)
    }
}

/// Snapshot used by IPC and tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualMicSnapshot {
    pub status: String,
    pub status_label: String,
    pub settings: VirtualMicSettings,
    pub meter: ChannelMeter,
    pub cables: Vec<VirtualCableMatch>,
    pub render_devices: Vec<CaptureDevice>,
    pub capture_hint: Option<String>,
    pub device_sample_rate: Option<u32>,
    pub mismatch_warning: Option<String>,
    pub feedback_warning: Option<String>,
    pub mixer_running: bool,
    pub last_error: Option<String>,
}

/// Inputs for the pure status state machine.
#[derive(Debug, Clone, Copy)]
pub struct VirtualMicStatusInput {
    pub cable_detected: bool,
    pub target_selected: bool,
    pub target_available: bool,
    pub enabled: bool,
    pub streaming: bool,
    pub disconnected: bool,
    pub error: bool,
}

/// Evaluate the user-facing virtual microphone status.
pub fn evaluate_virtual_mic_status(input: VirtualMicStatusInput) -> VirtualMicStatus {
    if input.error {
        return VirtualMicStatus::Error;
    }
    if input.disconnected || (input.target_selected && !input.target_available) {
        return VirtualMicStatus::DeviceDisconnected;
    }
    if !input.cable_detected && !input.target_available {
        return VirtualMicStatus::NotInstalled;
    }
    if input.enabled && input.streaming && input.target_available {
        return VirtualMicStatus::ConnectedStreaming;
    }
    VirtualMicStatus::InstalledNotConnected
}

/// Warn when the preferred output rate does not match the cable format.
pub fn sample_rate_mismatch_warning(
    preference: SampleRatePreference,
    device_rate: Option<u32>,
) -> Option<String> {
    let device_rate = device_rate?;
    match preference.requested_hz() {
        Some(wanted) if wanted != device_rate => Some(format!(
            "The cable is running at {device_rate} Hz, but the virtual mic is set to {wanted} Hz. Set the cable format in Windows Sound settings, or choose Match Device. Audio is converted to the cable format so playback can continue."
        )),
        None if device_rate != SAMPLE_RATE && device_rate != 44_100 => Some(format!(
            "The cable mix format is {device_rate} Hz. For the cleanest path, set CABLE Input and CABLE Output to 48 kHz in Windows Sound settings."
        )),
        _ => None,
    }
}

/// Feedback warning when monitoring or recapturing the cable.
pub fn evaluate_virtual_mic_feedback(
    mixer_mic: Option<&CaptureDevice>,
    monitor: Option<&CaptureDevice>,
    monitor_enabled: bool,
    cable: Option<&VirtualCableMatch>,
    target_render_name: Option<&str>,
) -> Option<String> {
    let capture_name = cable.map(|item| item.capture_name.as_str());
    let render_name = cable
        .map(|item| item.render_name.as_str())
        .or(target_render_name);
    if let (Some(mic), Some(capture_name)) = (mixer_mic, capture_name) {
        if names_overlap(&mic.name, capture_name) {
            return Some(
                "The mixer microphone is the virtual cable capture device. Choose a physical microphone so the cable does not feed back into itself."
                    .into(),
            );
        }
    }
    if monitor_enabled {
        if let (Some(monitor), Some(render_name)) = (monitor, render_name) {
            if names_overlap(&monitor.name, render_name) {
                return Some(
                    "Monitoring the virtual cable output will play the mix back into your speakers or headphones and can cause a feedback loop. Turn monitoring off, or monitor a different physical device."
                        .into(),
                );
            }
        }
        if let (Some(monitor), Some(capture_name)) = (monitor, capture_name) {
            if names_overlap(&monitor.name, capture_name) {
                return Some(
                    "The selected monitor device matches the cable capture side. Listening to the cable while it is also the virtual microphone causes echo and feedback."
                        .into(),
                );
            }
        }
    }
    None
}

fn names_overlap(left: &str, right: &str) -> bool {
    let a = left.to_ascii_lowercase();
    let b = right.to_ascii_lowercase();
    a == b || a.contains(&b) || b.contains(&a)
}

/// Pull mixed frames from the mixer tap.
pub trait MixedTapSource: Send + Sync {
    fn pull_or_silence(&self, dst: &mut [f32]);
}

impl MixedTapSource for MixerShared {
    fn pull_or_silence(&self, dst: &mut [f32]) {
        self.output_tap().pull_or_silence(dst);
    }
}

/// Records converted frames for tests.
#[derive(Debug)]
pub struct MockVirtualMicSink {
    written: Mutex<Vec<f32>>,
    format: Mutex<PlaybackDeviceFormat>,
}

impl MockVirtualMicSink {
    pub fn new() -> Self {
        Self {
            written: Mutex::new(Vec::new()),
            format: Mutex::new(PlaybackDeviceFormat {
                sample_rate: SAMPLE_RATE,
                channels: CHANNELS,
                bits_per_sample: 32,
                float: true,
            }),
        }
    }

    pub fn written(&self) -> Vec<f32> {
        self.written.lock().clone()
    }

    pub fn clear(&self) {
        self.written.lock().clear();
    }

    pub fn set_format(&self, format: PlaybackDeviceFormat) {
        *self.format.lock() = format;
    }

    pub fn format(&self) -> PlaybackDeviceFormat {
        *self.format.lock()
    }

    pub fn push_stereo(&self, frames: &[f32]) {
        self.written.lock().extend_from_slice(frames);
    }
}

impl Default for MockVirtualMicSink {
    fn default() -> Self {
        Self::new()
    }
}

/// Mixer sink that records 48 kHz stereo frames for a virtual cable.
pub struct VirtualMicSink {
    tap_out: MockVirtualMicSink,
}

impl VirtualMicSink {
    pub fn new() -> Self {
        Self {
            tap_out: MockVirtualMicSink::new(),
        }
    }

    pub fn written(&self) -> Vec<f32> {
        self.tap_out.written()
    }
}

impl Default for VirtualMicSink {
    fn default() -> Self {
        Self::new()
    }
}

impl MixerSink for VirtualMicSink {
    fn format(&self) -> MixerSinkFormat {
        MixerSinkFormat::default()
    }

    fn write_stereo_48k(&mut self, frames: &[f32]) -> EngineResult<()> {
        self.tap_out.push_stereo(frames);
        Ok(())
    }
}

/// Convert 48 kHz stereo `f32` into the endpoint mix format.
pub fn convert_mix_to_device(
    src_stereo_48k: &[f32],
    resampler: &mut LinearResampler,
    device: PlaybackDeviceFormat,
    stereo_scratch: &mut [f32],
    dst_bytes: &mut [u8],
) -> usize {
    resampler.set_rates(SAMPLE_RATE, device.sample_rate.max(1));
    let written = resampler.process_stereo(src_stereo_48k, stereo_scratch);
    let frames = written / CHANNELS as usize;
    write_frames_as_device(
        &stereo_scratch[..written],
        dst_bytes,
        device.channels,
        device.bits_per_sample,
        device.float,
    );
    frames
}

struct AtomicF32(AtomicU32);

impl AtomicF32 {
    fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }
    fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    fn store(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

struct VirtualMicShared {
    status: AtomicU32,
    peak: AtomicF32,
    rms: AtomicF32,
    streaming: AtomicBool,
    frames_rendered: AtomicU64,
}

impl VirtualMicShared {
    fn new() -> Self {
        Self {
            status: AtomicU32::new(VirtualMicStatus::NotInstalled.as_u32()),
            peak: AtomicF32::new(0.0),
            rms: AtomicF32::new(0.0),
            streaming: AtomicBool::new(false),
            frames_rendered: AtomicU64::new(0),
        }
    }

    fn set_status(&self, status: VirtualMicStatus) {
        self.status.store(status.as_u32(), Ordering::Release);
    }

    fn status(&self) -> VirtualMicStatus {
        VirtualMicStatus::from_u32(self.status.load(Ordering::Acquire))
    }

    fn store_meter(&self, peak: f32, rms: f32) {
        self.peak.store(peak);
        self.rms.store(rms);
    }

    fn meter(&self) -> ChannelMeter {
        ChannelMeter {
            peak: self.peak.load(),
            rms: self.rms.load(),
            clipped: self.peak.load() >= 0.99,
        }
    }
}

enum VirtualMicBackend {
    #[cfg(windows)]
    Windows,
    Mock {
        sink: Arc<MockVirtualMicSink>,
        format: PlaybackDeviceFormat,
    },
}

struct ActiveRender {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

type MeterCallback = Box<dyn Fn(ChannelMeter, VirtualMicSnapshot) + Send + Sync>;

/// Dedicated virtual-mic renderer. Independent of the UI and mixer control thread.
pub struct VirtualMicEngine {
    source: Arc<dyn MixedTapSource>,
    backend: VirtualMicBackend,
    shared: Arc<VirtualMicShared>,
    settings: Mutex<VirtualMicSettings>,
    endpoints: Mutex<EndpointCache>,
    active: Mutex<Option<ActiveRender>>,
    watcher: Mutex<Option<JoinHandle<()>>>,
    watcher_stop: Arc<AtomicBool>,
    monitor: Mutex<Option<JoinHandle<()>>>,
    monitor_stop: Arc<AtomicBool>,
    callback: Arc<Mutex<Option<MeterCallback>>>,
    last_error: Mutex<Option<String>>,
    device_sample_rate: Mutex<Option<u32>>,
    mixer_running: AtomicBool,
    mock_devices: Mutex<Option<(Vec<EndpointDescriptor>, Vec<EndpointDescriptor>)>>,
    mock_drift: Mutex<DriftBuffer>,
    mock_resampler: Mutex<LinearResampler>,
}

#[derive(Clone, Default)]
struct EndpointCache {
    render: Vec<EndpointDescriptor>,
    capture: Vec<EndpointDescriptor>,
}

impl VirtualMicEngine {
    pub fn new(source: Arc<dyn MixedTapSource>) -> EngineResult<Self> {
        #[cfg(windows)]
        let backend = VirtualMicBackend::Windows;
        #[cfg(not(windows))]
        let backend = VirtualMicBackend::Mock {
            sink: Arc::new(MockVirtualMicSink::new()),
            format: default_device_format(),
        };
        Ok(Self::with_backend(source, backend))
    }

    pub fn mock(source: Arc<dyn MixedTapSource>) -> Self {
        Self::with_backend(
            source,
            VirtualMicBackend::Mock {
                sink: Arc::new(MockVirtualMicSink::new()),
                format: default_device_format(),
            },
        )
    }

    fn with_backend(source: Arc<dyn MixedTapSource>, backend: VirtualMicBackend) -> Self {
        Self {
            source,
            backend,
            shared: Arc::new(VirtualMicShared::new()),
            settings: Mutex::new(VirtualMicSettings::default()),
            endpoints: Mutex::new(EndpointCache::default()),
            active: Mutex::new(None),
            watcher: Mutex::new(None),
            watcher_stop: Arc::new(AtomicBool::new(false)),
            monitor: Mutex::new(None),
            monitor_stop: Arc::new(AtomicBool::new(false)),
            callback: Arc::new(Mutex::new(None)),
            last_error: Mutex::new(None),
            device_sample_rate: Mutex::new(None),
            mixer_running: AtomicBool::new(false),
            mock_devices: Mutex::new(None),
            mock_drift: Mutex::new(DriftBuffer::new()),
            mock_resampler: Mutex::new(LinearResampler::new(SAMPLE_RATE, SAMPLE_RATE)),
        }
    }

    pub fn mock_sink(&self) -> Option<Arc<MockVirtualMicSink>> {
        match &self.backend {
            VirtualMicBackend::Mock { sink, .. } => Some(sink.clone()),
            #[cfg(windows)]
            VirtualMicBackend::Windows => None,
        }
    }

    pub fn set_mock_devices(
        &self,
        render: Vec<EndpointDescriptor>,
        capture: Vec<EndpointDescriptor>,
    ) {
        *self.mock_devices.lock() = Some((render, capture));
    }

    pub fn set_mock_format(&self, format: PlaybackDeviceFormat) {
        if let Some(sink) = self.mock_sink() {
            sink.set_format(format);
        }
        *self.device_sample_rate.lock() = Some(format.sample_rate);
    }

    pub fn set_mixer_running(&self, running: bool) {
        self.mixer_running.store(running, Ordering::Release);
    }

    pub fn settings(&self) -> VirtualMicSettings {
        self.settings.lock().clone()
    }

    pub fn apply_settings(&self, settings: VirtualMicSettings) -> EngineResult<VirtualMicSettings> {
        let settings = settings.sanitized();
        let restart = {
            let current = self.settings.lock();
            current.enabled != settings.enabled
                || current.target_device_id != settings.target_device_id
                || current.sample_rate != settings.sample_rate
        };
        *self.settings.lock() = settings.clone();
        if restart {
            if settings.enabled {
                self.start()?;
            } else {
                self.stop()?;
            }
        }
        self.refresh_status();
        Ok(settings)
    }

    pub fn set_callback(
        &self,
        callback: impl Fn(ChannelMeter, VirtualMicSnapshot) + Send + Sync + 'static,
    ) {
        *self.callback.lock() = Some(Box::new(callback));
        self.ensure_watcher();
    }

    pub fn refresh_devices(&self) -> EngineResult<()> {
        let (render, capture) = self.enumerate_endpoints()?;
        *self.endpoints.lock() = EndpointCache { render, capture };
        self.maybe_select_default_cable();
        self.handle_device_graph_change()?;
        self.refresh_status();
        Ok(())
    }

    pub fn start(&self) -> EngineResult<()> {
        self.refresh_devices_quiet();
        let settings = self.settings.lock().clone();
        if !settings.enabled {
            self.refresh_status();
            return Ok(());
        }
        let Some(device_id) = self.resolve_target_id() else {
            self.stop_threads();
            self.shared.streaming.store(false, Ordering::Release);
            self.refresh_status();
            return Ok(());
        };
        if !self.device_available(&device_id) {
            self.stop_threads();
            self.shared.streaming.store(false, Ordering::Release);
            self.shared.set_status(VirtualMicStatus::DeviceDisconnected);
            *self.last_error.lock() = Some(
                "The selected virtual cable is not available. Reconnect it or choose another device."
                    .into(),
            );
            return Ok(());
        }
        if self.active.lock().is_some() {
            self.refresh_status();
            return Ok(());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let join = match &self.backend {
            #[cfg(windows)]
            VirtualMicBackend::Windows => crate::windows_backend::spawn_virtual_mic_render(
                device_id,
                self.source.clone(),
                self.shared_for_backend(),
                stop.clone(),
            )?,
            VirtualMicBackend::Mock { sink, format } => {
                let device_format = sink.format();
                *self.device_sample_rate.lock() =
                    Some(device_format.sample_rate.max(format.sample_rate));
                self.mock_drift.lock().clear();
                *self.mock_resampler.lock() =
                    LinearResampler::new(SAMPLE_RATE, device_format.sample_rate);
                spawn_mock_idle(stop.clone())
            }
        };
        *self.active.lock() = Some(ActiveRender {
            stop,
            join: Some(join),
        });
        self.shared.streaming.store(true, Ordering::Release);
        *self.last_error.lock() = None;
        self.ensure_watcher();
        self.ensure_monitor();
        self.refresh_status();
        info!("virtual microphone render started");
        Ok(())
    }

    pub fn stop(&self) -> EngineResult<()> {
        self.stop_threads();
        self.shared.streaming.store(false, Ordering::Release);
        self.shared.store_meter(0.0, 0.0);
        self.refresh_status();
        info!("virtual microphone render stopped");
        Ok(())
    }

    pub fn reconnect(&self) -> EngineResult<()> {
        self.stop_threads();
        self.shared.streaming.store(false, Ordering::Release);
        *self.last_error.lock() = None;
        self.refresh_devices()?;
        if self.settings.lock().enabled {
            self.start()?;
        }
        Ok(())
    }

    /// Drive the mock renderer without waiting on a real device.
    pub fn pump_mock(&self, frames: u64) -> EngineResult<VirtualMicSnapshot> {
        let sink = self.mock_sink().ok_or_else(|| {
            EngineError::Message(
                "pump_mock is only available on the mock virtual mic backend".into(),
            )
        })?;
        if self.active.lock().is_none() {
            return Ok(self.snapshot());
        }
        render_mock_block(
            self.source.as_ref(),
            sink.as_ref(),
            &self.shared,
            sink.format(),
            frames as usize,
            &mut self.mock_drift.lock(),
            &mut self.mock_resampler.lock(),
        );
        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> VirtualMicSnapshot {
        self.build_snapshot(None, None, false)
    }

    pub fn snapshot_with_mixer(
        &self,
        mixer_mic: Option<&CaptureDevice>,
        monitor: Option<&CaptureDevice>,
        monitor_enabled: bool,
    ) -> VirtualMicSnapshot {
        self.build_snapshot(mixer_mic, monitor, monitor_enabled)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn shutdown(&self) {
        let _ = self.stop();
        self.watcher_stop.store(true, Ordering::Release);
        self.monitor_stop.store(true, Ordering::Release);
        if let Some(join) = self.watcher.lock().take() {
            let _ = join.join();
        }
        if let Some(join) = self.monitor.lock().take() {
            let _ = join.join();
        }
        info!("virtual microphone shut down");
    }

    fn build_snapshot(
        &self,
        mixer_mic: Option<&CaptureDevice>,
        monitor: Option<&CaptureDevice>,
        monitor_enabled: bool,
    ) -> VirtualMicSnapshot {
        let settings = self.settings.lock().clone();
        let cache = self.endpoints.lock().clone();
        let cables = detect_virtual_cables(&cache.render, &cache.capture);
        let render_devices = cache
            .render
            .iter()
            .map(EndpointDescriptor::as_capture_device)
            .collect::<Vec<_>>();
        let target = settings.target_device_id.as_deref();
        let selected_cable = target
            .and_then(|id| cables.iter().find(|cable| cable.render_id == id))
            .cloned();
        let first_cable = cables.first().cloned();
        let target_device = target
            .and_then(|id| cache.render.iter().find(|device| device.id == id))
            .cloned();
        let capture_hint = selected_cable
            .as_ref()
            .map(|cable| cable.capture_name.clone())
            .or_else(|| {
                target_device
                    .as_ref()
                    .map(|device| manual_capture_hint(&device.name, &cache.capture))
            })
            .or_else(|| first_cable.as_ref().map(|cable| cable.capture_name.clone()));
        let device_sample_rate = *self.device_sample_rate.lock();
        let status = self.shared.status();
        VirtualMicSnapshot {
            status: status.as_str().into(),
            status_label: status.label().into(),
            settings: settings.clone(),
            meter: self.shared.meter(),
            cables,
            render_devices,
            capture_hint: capture_hint.clone(),
            device_sample_rate,
            mismatch_warning: sample_rate_mismatch_warning(
                settings.preference(),
                device_sample_rate,
            ),
            feedback_warning: evaluate_virtual_mic_feedback(
                mixer_mic,
                monitor,
                monitor_enabled,
                selected_cable.as_ref().or(first_cable.as_ref()),
                target_device.as_ref().map(|device| device.name.as_str()),
            ),
            mixer_running: self.mixer_running.load(Ordering::Acquire),
            last_error: self.last_error.lock().clone(),
        }
    }

    fn refresh_status(&self) {
        let settings = self.settings.lock().clone();
        let cache = self.endpoints.lock().clone();
        let cables = detect_virtual_cables(&cache.render, &cache.capture);
        let target_id = settings
            .target_device_id
            .clone()
            .or_else(|| cables.first().map(|cable| cable.render_id.clone()));
        let target_available = target_id
            .as_deref()
            .map(|id| cache.render.iter().any(|device| device.id == id))
            .unwrap_or(false);
        let error =
            self.last_error.lock().is_some() && self.shared.status() == VirtualMicStatus::Error;
        let disconnected = target_id.is_some() && !target_available;
        let status = evaluate_virtual_mic_status(VirtualMicStatusInput {
            cable_detected: !cables.is_empty(),
            target_selected: target_id.is_some(),
            target_available,
            enabled: settings.enabled,
            streaming: self.shared.streaming.load(Ordering::Acquire),
            disconnected,
            error,
        });
        if self.shared.status() != VirtualMicStatus::Error || !error {
            self.shared.set_status(status);
        }
    }

    fn enumerate_endpoints(
        &self,
    ) -> EngineResult<(Vec<EndpointDescriptor>, Vec<EndpointDescriptor>)> {
        if let Some((render, capture)) = self.mock_devices.lock().clone() {
            return Ok((render, capture));
        }
        match &self.backend {
            VirtualMicBackend::Mock { .. } => Ok((Vec::new(), Vec::new())),
            #[cfg(windows)]
            VirtualMicBackend::Windows => Ok((
                crate::list_endpoints(DeviceFlow::Render)?,
                crate::list_endpoints(DeviceFlow::Capture)?,
            )),
        }
    }

    fn refresh_devices_quiet(&self) {
        if let Ok((render, capture)) = self.enumerate_endpoints() {
            *self.endpoints.lock() = EndpointCache { render, capture };
            self.maybe_select_default_cable();
        }
    }

    fn maybe_select_default_cable(&self) {
        let mut settings = self.settings.lock();
        if settings.target_device_id.is_some() {
            if let Some(id) = settings.target_device_id.clone() {
                if let Some(device) = self
                    .endpoints
                    .lock()
                    .render
                    .iter()
                    .find(|device| device.id == id)
                {
                    settings.target_device_name = Some(device.name.clone());
                }
            }
            return;
        }
        let cache = self.endpoints.lock();
        let cables = detect_virtual_cables(&cache.render, &cache.capture);
        if let Some(cable) = cables.first() {
            settings.target_device_id = Some(cable.render_id.clone());
            settings.target_device_name = Some(cable.render_name.clone());
        }
    }

    fn resolve_target_id(&self) -> Option<String> {
        let settings = self.settings.lock();
        if let Some(id) = settings.target_device_id.clone() {
            return Some(id);
        }
        drop(settings);
        let cache = self.endpoints.lock();
        detect_virtual_cables(&cache.render, &cache.capture)
            .first()
            .map(|cable| cable.render_id.clone())
    }

    fn device_available(&self, device_id: &str) -> bool {
        self.endpoints
            .lock()
            .render
            .iter()
            .any(|device| device.id == device_id)
    }

    fn handle_device_graph_change(&self) -> EngineResult<()> {
        let settings = self.settings.lock().clone();
        let Some(target) = settings
            .target_device_id
            .clone()
            .or_else(|| self.resolve_target_id())
        else {
            if self.active.lock().is_some() {
                self.stop_threads();
                self.shared.streaming.store(false, Ordering::Release);
            }
            return Ok(());
        };
        let available = self.device_available(&target);
        let running = self.active.lock().is_some();
        if settings.enabled && available && !running {
            self.start()?;
        } else if running && !available {
            self.stop_threads();
            self.shared.streaming.store(false, Ordering::Release);
            self.shared.set_status(VirtualMicStatus::DeviceDisconnected);
            *self.last_error.lock() = Some("The virtual cable disconnected.".into());
        }
        Ok(())
    }

    fn stop_threads(&self) {
        if let Some(mut active) = self.active.lock().take() {
            active.stop.store(true, Ordering::Release);
            if let Some(join) = active.join.take() {
                let _ = join.join();
            }
        }
    }

    fn ensure_watcher(&self) {
        let mut watcher = self.watcher.lock();
        if watcher.is_some() {
            return;
        }
        self.watcher_stop.store(false, Ordering::Release);
        let stop = self.watcher_stop.clone();
        let shared = self.shared.clone();
        let callback = self.callback.clone();
        match thread::Builder::new()
            .name("virtual-mic-meters".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if callback.lock().is_some() {
                        let meter = shared.meter();
                        let snapshot = VirtualMicSnapshot {
                            status: shared.status().as_str().into(),
                            status_label: shared.status().label().into(),
                            settings: VirtualMicSettings::default(),
                            meter,
                            cables: Vec::new(),
                            render_devices: Vec::new(),
                            capture_hint: None,
                            device_sample_rate: None,
                            mismatch_warning: None,
                            feedback_warning: None,
                            mixer_running: false,
                            last_error: None,
                        };
                        if let Some(callback) = callback.lock().as_ref() {
                            callback(meter, snapshot);
                        }
                    }
                    thread::sleep(Duration::from_millis(METER_INTERVAL_MS));
                }
            }) {
            Ok(handle) => *watcher = Some(handle),
            Err(err) => {
                warn!(error = %err, "failed to start virtual mic meter watcher");
                *self.last_error.lock() = Some(err.to_string());
            }
        }
    }

    fn ensure_monitor(&self) {
        let mut monitor = self.monitor.lock();
        if monitor.is_some() {
            return;
        }
        self.monitor_stop.store(false, Ordering::Release);
        let stop = self.monitor_stop.clone();
        // Device graph polling lives on the controller for mock tests. The
        // Windows render thread reports disconnects; the studio controller
        // also forwards IMMNotificationClient events through refresh_devices.
        match thread::Builder::new()
            .name("virtual-mic-idle-monitor".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(250));
                }
            }) {
            Ok(handle) => *monitor = Some(handle),
            Err(err) => warn!(error = %err, "failed to start virtual mic monitor"),
        }
    }

    #[cfg(windows)]
    fn shared_for_backend(&self) -> VirtualMicSharedHandle {
        VirtualMicSharedHandle {
            status: self.shared.clone(),
            last_error_flag: Arc::new(AtomicBool::new(false)),
            device_rate: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl Drop for VirtualMicEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Shared state the WASAPI thread updates without taking studio locks.
#[derive(Clone)]
pub struct VirtualMicSharedHandle {
    status: Arc<VirtualMicShared>,
    last_error_flag: Arc<AtomicBool>,
    device_rate: Arc<AtomicU32>,
}

impl VirtualMicSharedHandle {
    pub fn set_streaming(&self, streaming: bool) {
        self.status.streaming.store(streaming, Ordering::Release);
        if streaming {
            self.status.set_status(VirtualMicStatus::ConnectedStreaming);
        }
    }

    pub fn set_disconnected(&self) {
        self.status.streaming.store(false, Ordering::Release);
        self.status.set_status(VirtualMicStatus::DeviceDisconnected);
        self.last_error_flag.store(true, Ordering::Release);
    }

    pub fn set_error(&self) {
        self.status.streaming.store(false, Ordering::Release);
        self.status.set_status(VirtualMicStatus::Error);
        self.last_error_flag.store(true, Ordering::Release);
    }

    pub fn store_meter(&self, peak: f32, rms: f32) {
        self.status.store_meter(peak, rms);
    }

    pub fn add_frames(&self, frames: u64) {
        self.status
            .frames_rendered
            .fetch_add(frames, Ordering::Relaxed);
    }

    pub fn set_device_rate(&self, rate: u32) {
        self.device_rate.store(rate, Ordering::Release);
    }
}

fn default_device_format() -> PlaybackDeviceFormat {
    PlaybackDeviceFormat {
        sample_rate: SAMPLE_RATE,
        channels: CHANNELS,
        bits_per_sample: 32,
        float: true,
    }
}

fn spawn_mock_idle(stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("mock-virtual-mic".into())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(10));
            }
        })
        .unwrap_or_else(|_| thread::spawn(|| {}))
}

fn render_mock_block(
    source: &dyn MixedTapSource,
    sink: &MockVirtualMicSink,
    shared: &VirtualMicShared,
    format: PlaybackDeviceFormat,
    frames: usize,
    drift: &mut DriftBuffer,
    resampler: &mut LinearResampler,
) {
    let mut incoming = vec![0.0f32; frames * CHANNELS as usize];
    source.pull_or_silence(&mut incoming);
    drift.push(&incoming);
    drift.absorb_drift();
    let mut stereo_48k = vec![0.0f32; frames * CHANNELS as usize];
    drift.pull_or_silence(&mut stereo_48k);
    let out_frames = ((frames as u64 * u64::from(format.sample_rate.max(1)))
        / u64::from(SAMPLE_RATE)
        + 4) as usize;
    let mut stereo_out = vec![0.0f32; out_frames.max(frames) * CHANNELS as usize];
    let mut bytes = vec![
        0u8;
        out_frames.max(frames)
            * format.channels.max(1) as usize
            * (format.bits_per_sample.max(8) as usize / 8)
    ];
    let written =
        convert_mix_to_device(&stereo_48k, resampler, format, &mut stereo_out, &mut bytes);
    sink.push_stereo(&stereo_out[..written * CHANNELS as usize]);
    let (peak, rms) = peak_rms(&stereo_48k);
    shared.store_meter(peak, rms);
    shared
        .frames_rendered
        .fetch_add(frames as u64, Ordering::Relaxed);
}

fn peak_rms(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut peak = 0.0f32;
    let mut sq = 0.0f32;
    for sample in samples {
        peak = peak.max(sample.abs());
        sq += sample * sample;
    }
    (peak, (sq / samples.len() as f32).sqrt())
}

/// Render one device period from the tap through the drift buffer.
#[allow(clippy::too_many_arguments)]
pub fn render_period(
    source: &dyn MixedTapSource,
    drift: &mut DriftBuffer,
    resampler: &mut LinearResampler,
    device: PlaybackDeviceFormat,
    device_frames: usize,
    tap_scratch: &mut [f32],
    stereo_48k: &mut [f32],
    stereo_out: &mut [f32],
    dst_bytes: &mut [u8],
) -> (usize, f32, f32) {
    let tap_samples = tap_scratch.len().min(stereo_48k.len());
    source.pull_or_silence(&mut tap_scratch[..tap_samples]);
    drift.push(&tap_scratch[..tap_samples]);
    drift.absorb_drift();
    let needed_48k = needed_source_samples(device_frames, device.sample_rate);
    let pull = needed_48k.min(stereo_48k.len());
    drift.pull_or_silence(&mut stereo_48k[..pull]);
    if pull < stereo_48k.len() {
        stereo_48k[pull..].fill(0.0);
    }
    let written = convert_mix_to_device(
        &stereo_48k[..pull],
        resampler,
        device,
        stereo_out,
        dst_bytes,
    );
    let (peak, rms) = peak_rms(&stereo_48k[..pull]);
    (written, peak, rms)
}

pub fn needed_source_samples(device_frames: usize, device_rate: u32) -> usize {
    if device_rate == 0 {
        return device_frames * CHANNELS as usize;
    }
    let frames = ((device_frames as u64 * u64::from(SAMPLE_RATE)).div_ceil(u64::from(device_rate))
        + 2) as usize;
    frames * CHANNELS as usize
}

pub fn sleep_interruptible(stop: &AtomicBool, millis: u64) {
    let steps = (millis / 50).max(1);
    for _ in 0..steps {
        if stop.load(Ordering::Acquire) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub const VIRTUAL_MIC_BACKOFF_START_MS: u64 = BACKOFF_START_MS;
pub const VIRTUAL_MIC_BACKOFF_MAX_MS: u64 = BACKOFF_MAX_MS;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cable::CableKind;
    use crate::sink::MixedOutputTap;
    use crate::types::DeviceFlow;

    struct TapSource {
        tap: MixedOutputTap,
    }

    impl MixedTapSource for TapSource {
        fn pull_or_silence(&self, dst: &mut [f32]) {
            self.tap.pull_or_silence(dst);
        }
    }

    fn cable_devices() -> (Vec<EndpointDescriptor>, Vec<EndpointDescriptor>) {
        (
            vec![
                EndpointDescriptor {
                    id: "cable-in".into(),
                    name: "CABLE Input (VB-Audio Virtual Cable)".into(),
                    hardware_id: Some("VBAudioVACWDM".into()),
                    flow: DeviceFlow::Render,
                    is_default: false,
                },
                EndpointDescriptor {
                    id: "speakers".into(),
                    name: "Speakers".into(),
                    hardware_id: None,
                    flow: DeviceFlow::Render,
                    is_default: true,
                },
            ],
            vec![EndpointDescriptor {
                id: "cable-out".into(),
                name: "CABLE Output (VB-Audio Virtual Cable)".into(),
                hardware_id: Some("VBAudioVACWDM".into()),
                flow: DeviceFlow::Capture,
                is_default: false,
            }],
        )
    }

    #[test]
    fn status_transitions_cover_install_connect_disconnect_and_error() {
        assert_eq!(
            evaluate_virtual_mic_status(VirtualMicStatusInput {
                cable_detected: false,
                target_selected: false,
                target_available: false,
                enabled: false,
                streaming: false,
                disconnected: false,
                error: false,
            }),
            VirtualMicStatus::NotInstalled
        );
        assert_eq!(
            evaluate_virtual_mic_status(VirtualMicStatusInput {
                cable_detected: true,
                target_selected: true,
                target_available: true,
                enabled: false,
                streaming: false,
                disconnected: false,
                error: false,
            }),
            VirtualMicStatus::InstalledNotConnected
        );
        assert_eq!(
            evaluate_virtual_mic_status(VirtualMicStatusInput {
                cable_detected: true,
                target_selected: true,
                target_available: true,
                enabled: true,
                streaming: true,
                disconnected: false,
                error: false,
            }),
            VirtualMicStatus::ConnectedStreaming
        );
        assert_eq!(
            evaluate_virtual_mic_status(VirtualMicStatusInput {
                cable_detected: true,
                target_selected: true,
                target_available: false,
                enabled: true,
                streaming: false,
                disconnected: true,
                error: false,
            }),
            VirtualMicStatus::DeviceDisconnected
        );
        assert_eq!(
            evaluate_virtual_mic_status(VirtualMicStatusInput {
                cable_detected: true,
                target_selected: true,
                target_available: true,
                enabled: true,
                streaming: false,
                disconnected: false,
                error: true,
            }),
            VirtualMicStatus::Error
        );
    }

    #[test]
    fn no_cable_engine_stays_not_installed_and_does_not_crash() {
        let tap = Arc::new(TapSource {
            tap: MixedOutputTap::new(1024),
        });
        let engine = VirtualMicEngine::mock(tap);
        engine.refresh_devices().unwrap();
        let snapshot = engine.snapshot();
        assert_eq!(snapshot.status, "notInstalled");
        engine
            .apply_settings(VirtualMicSettings {
                enabled: true,
                ..VirtualMicSettings::default()
            })
            .unwrap();
        let enabled = engine.snapshot();
        assert_eq!(enabled.status, "notInstalled");
        engine.reconnect().unwrap();
        engine.shutdown();
    }

    #[test]
    fn mock_render_converts_and_reconnects_after_device_returns() {
        let tap = Arc::new(TapSource {
            tap: MixedOutputTap::new(4096),
        });
        let engine = VirtualMicEngine::mock(tap.clone());
        let (render, capture) = cable_devices();
        engine.set_mock_devices(render.clone(), capture.clone());
        engine.refresh_devices().unwrap();
        assert_eq!(engine.snapshot().status, "installedNotConnected");
        assert_eq!(
            engine.snapshot().capture_hint.as_deref(),
            Some("CABLE Output (VB-Audio Virtual Cable)")
        );

        engine
            .apply_settings(VirtualMicSettings {
                enabled: true,
                target_device_id: Some("cable-in".into()),
                target_device_name: Some("CABLE Input (VB-Audio Virtual Cable)".into()),
                sample_rate: "hz48000".into(),
            })
            .unwrap();
        tap.tap
            .push(&[0.25, -0.25, 0.25, -0.25, 0.25, -0.25, 0.25, -0.25]);
        engine.pump_mock(4).unwrap();
        let written = engine.mock_sink().unwrap().written();
        assert!(!written.is_empty());
        assert_eq!(engine.snapshot().status, "connectedStreaming");

        engine.set_mock_devices(
            vec![EndpointDescriptor {
                id: "speakers".into(),
                name: "Speakers".into(),
                hardware_id: None,
                flow: DeviceFlow::Render,
                is_default: true,
            }],
            capture.clone(),
        );
        engine.refresh_devices().unwrap();
        assert_eq!(engine.snapshot().status, "deviceDisconnected");

        engine.set_mock_devices(render, capture);
        engine.refresh_devices().unwrap();
        assert_eq!(engine.snapshot().status, "connectedStreaming");
        engine.shutdown();
    }

    #[test]
    fn format_conversion_resamples_48k_to_44100() {
        let src_frames = 480;
        let mut src = vec![0.0f32; src_frames * 2];
        for frame in 0..src_frames {
            src[frame * 2] = 0.2;
            src[frame * 2 + 1] = -0.2;
        }
        let device = PlaybackDeviceFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            float: false,
        };
        let mut resampler = LinearResampler::new(48_000, 44_100);
        let mut stereo = vec![0.0f32; 512 * 2];
        let mut bytes = vec![0u8; 512 * 4];
        let frames = convert_mix_to_device(&src, &mut resampler, device, &mut stereo, &mut bytes);
        assert!(frames > 0);
        assert!(frames < src_frames);
        assert!(bytes.iter().any(|byte| *byte != 0));
    }

    #[test]
    fn mismatch_warning_when_preference_differs_from_device() {
        let warning = sample_rate_mismatch_warning(SampleRatePreference::Hz48000, Some(44_100));
        assert!(warning.unwrap().contains("44100"));
        assert!(
            sample_rate_mismatch_warning(SampleRatePreference::MatchDevice, Some(48_000)).is_none()
        );
    }

    #[test]
    fn virtual_mic_sink_records_mixer_frames() {
        let mut sink = VirtualMicSink::new();
        sink.write_stereo_48k(&[0.1, -0.1]).unwrap();
        assert_eq!(sink.written(), vec![0.1, -0.1]);
    }

    #[test]
    fn feedback_warns_when_monitoring_cable_output() {
        let cable = VirtualCableMatch {
            kind: CableKind::VbCable,
            render_id: "in".into(),
            render_name: "CABLE Input (VB-Audio Virtual Cable)".into(),
            capture_id: Some("out".into()),
            capture_name: "CABLE Output (VB-Audio Virtual Cable)".into(),
            hardware_id: None,
        };
        let monitor = CaptureDevice {
            id: "in".into(),
            name: "CABLE Input (VB-Audio Virtual Cable)".into(),
            flow: DeviceFlow::Render,
            is_default: false,
            is_available: true,
        };
        let warning = evaluate_virtual_mic_feedback(
            None,
            Some(&monitor),
            true,
            Some(&cable),
            Some(&cable.render_name),
        );
        assert!(warning.unwrap().contains("feedback"));
    }
}
