//! Event-driven WASAPI capture loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, IAudioCaptureClient, IAudioClient, IMMDevice, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::error::{EngineError, EngineResult};
use crate::format::{
    convert_packet, max_output_samples, LinearResampler, SampleKind, SourceFormat, CHANNELS,
    SAMPLE_RATE,
};
use crate::ring::RollingBuffer;
use crate::types::CaptureSource;

use super::com::{create_enumerator, ComGuard};
use super::devices::{data_flow, device_from_id};
use super::notification::NotificationMonitor;
use super::process_loopback::activate_process_loopback;
use super::sessions::process_is_running;

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const REFTIMES_PER_SEC: i64 = 10_000_000;
const BACKOFF_START_MS: u64 = 200;
const BACKOFF_MAX_MS: u64 = 4_000;

pub fn spawn_capture(
    source: CaptureSource,
    buffer: Arc<RollingBuffer>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-capture".into())
        .spawn(move || {
            if let Err(err) = run_capture_thread(source, buffer, stop, paused) {
                warn!(error = %err, "WASAPI capture thread exited");
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start capture thread: {err}")))
}

fn run_capture_thread(
    source: CaptureSource,
    buffer: Arc<RollingBuffer>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> EngineResult<()> {
    let _com = ComGuard::new()?;
    let monitor = NotificationMonitor::start().ok();
    let mut backoff = BACKOFF_START_MS;

    while !stop.load(Ordering::Acquire) {
        match open_and_capture(&source, &buffer, &stop, &paused, monitor.as_ref()) {
            Ok(()) => break,
            Err(EngineError::ProcessLoopbackUnsupported) => {
                warn!("application loopback is not supported on this Windows build");
                return Err(EngineError::ProcessLoopbackUnsupported);
            }
            Err(EngineError::ProcessExited) => {
                warn!("captured process exited");
                return Err(EngineError::ProcessExited);
            }
            Err(err) => {
                warn!(error = %err, backoff_ms = backoff, "capture interrupted; retrying");
                sleep_interruptible(&stop, backoff);
                backoff = (backoff.saturating_mul(2)).min(BACKOFF_MAX_MS);
            }
        }
    }
    Ok(())
}

fn open_and_capture(
    source: &CaptureSource,
    buffer: &RollingBuffer,
    stop: &AtomicBool,
    paused: &AtomicBool,
    monitor: Option<&NotificationMonitor>,
) -> EngineResult<()> {
    if let CaptureSource::Application { pid } = source {
        if !process_is_running(*pid) {
            return Err(EngineError::ProcessExited);
        }
    }

    let client = open_client(source)?;
    let format = negotiate_format(&client, source)?;
    initialize_client(&client, &format, source)?;

    let capture: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|err| EngineError::backend(format!("IAudioCaptureClient failed: {err}")))?;

    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|err| EngineError::backend(format!("CreateEventW failed: {err}")))?;
    let event_guard = EventHandle(event);
    unsafe { client.SetEventHandle(event) }
        .map_err(|err| EngineError::backend(format!("SetEventHandle failed: {err}")))?;
    unsafe { client.Start() }
        .map_err(|err| EngineError::backend(format!("IAudioClient::Start failed: {err}")))?;

    info!(
        ?source,
        sample_rate = format.sample_rate,
        channels = format.channels,
        "WASAPI capture running"
    );

    let result = capture_loop(CaptureLoop {
        client: &client,
        capture: &capture,
        event,
        format: &format,
        source,
        buffer,
        stop,
        paused,
        monitor,
    });

    let _ = unsafe { client.Stop() };
    drop(event_guard);
    result
}

struct CaptureLoop<'a> {
    client: &'a IAudioClient,
    capture: &'a IAudioCaptureClient,
    event: HANDLE,
    format: &'a SourceFormat,
    source: &'a CaptureSource,
    buffer: &'a RollingBuffer,
    stop: &'a AtomicBool,
    paused: &'a AtomicBool,
    monitor: Option<&'a NotificationMonitor>,
}

fn capture_loop(args: CaptureLoop<'_>) -> EngineResult<()> {
    let CaptureLoop {
        client,
        capture,
        event,
        format,
        source,
        buffer,
        stop,
        paused,
        monitor,
    } = args;
    let max_frames = unsafe { client.GetBufferSize() }.unwrap_or(2048) as usize;
    let src_channels = format.channels.max(1) as usize;
    let mut decode = vec![0.0f32; max_frames.saturating_mul(src_channels).max(2)];
    let mut stereo = vec![0.0f32; max_frames.saturating_mul(2).max(2)];
    let mut converted = vec![0.0f32; max_output_samples(max_frames, format.sample_rate).max(4)];
    let mut silent = vec![0u8; max_frames.saturating_mul(format.bytes_per_frame()).max(4)];
    let mut resampler = LinearResampler::new(format.sample_rate, SAMPLE_RATE);
    let follow_default = matches!(
        source,
        CaptureSource::SystemOutput {
            follow_default: true,
            device_id: None
        } | CaptureSource::Microphone { device_id: None }
    );

    while !stop.load(Ordering::Acquire) {
        if let CaptureSource::Application { pid } = source {
            if !process_is_running(*pid) {
                return Err(EngineError::ProcessExited);
            }
        }
        if let Some(monitor) = monitor {
            let _ = monitor.drain();
            if follow_default && monitor.take_default_changed() {
                return Err(EngineError::DeviceDisconnected);
            }
        }

        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // 0x102 = WAIT_TIMEOUT. Other failures fall through to a packet poll.
        }

        loop {
            let packet = match unsafe { capture.GetNextPacketSize() } {
                Ok(size) => size,
                Err(err) => {
                    return Err(EngineError::backend(format!(
                        "GetNextPacketSize failed: {err}"
                    )));
                }
            };
            if packet == 0 {
                break;
            }

            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.map_err(
                |err| EngineError::backend(format!("IAudioCaptureClient::GetBuffer failed: {err}")),
            )?;

            let frames = frames as usize;
            let bytes_needed = frames.saturating_mul(format.bytes_per_frame());
            if decode.len() < frames.saturating_mul(src_channels) {
                decode.resize(frames.saturating_mul(src_channels), 0.0);
            }
            if stereo.len() < frames.saturating_mul(2) {
                stereo.resize(frames.saturating_mul(2), 0.0);
            }
            let out_needed = max_output_samples(frames, format.sample_rate);
            if converted.len() < out_needed {
                converted.resize(out_needed, 0.0);
            }

            if !paused.load(Ordering::Acquire) {
                let bytes = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    if silent.len() < bytes_needed {
                        silent.resize(bytes_needed, 0);
                    } else {
                        silent[..bytes_needed].fill(0);
                    }
                    &silent[..bytes_needed]
                } else {
                    unsafe { std::slice::from_raw_parts(data, bytes_needed) }
                };
                let written = convert_packet(
                    *format,
                    bytes,
                    &mut decode,
                    &mut stereo,
                    &mut resampler,
                    &mut converted,
                );
                if written > 0 {
                    buffer.push_samples(&converted[..written]);
                }
            }

            unsafe { capture.ReleaseBuffer(frames as u32) }
                .map_err(|err| EngineError::backend(format!("ReleaseBuffer failed: {err}")))?;
        }
    }
    Ok(())
}

fn open_client(source: &CaptureSource) -> EngineResult<IAudioClient> {
    match source {
        CaptureSource::Application { pid } => activate_process_loopback(*pid),
        CaptureSource::SystemOutput {
            device_id,
            follow_default,
        } => {
            let device = open_device(
                DevicePick {
                    id: device_id.as_deref(),
                    follow_default: *follow_default,
                },
                crate::types::DeviceFlow::Render,
            )?;
            unsafe {
                device.Activate::<IAudioClient>(windows::Win32::System::Com::CLSCTX_ALL, None)
            }
            .map_err(|err| EngineError::backend(format!("IAudioClient activate failed: {err}")))
        }
        CaptureSource::Microphone { device_id } => {
            let device = open_device(
                DevicePick {
                    id: device_id.as_deref(),
                    follow_default: device_id.is_none(),
                },
                crate::types::DeviceFlow::Capture,
            )?;
            unsafe {
                device.Activate::<IAudioClient>(windows::Win32::System::Com::CLSCTX_ALL, None)
            }
            .map_err(|err| EngineError::backend(format!("IAudioClient activate failed: {err}")))
        }
    }
}

struct DevicePick<'a> {
    id: Option<&'a str>,
    follow_default: bool,
}

fn open_device(pick: DevicePick<'_>, flow: crate::types::DeviceFlow) -> EngineResult<IMMDevice> {
    let enumerator = create_enumerator()?;
    if pick.follow_default || pick.id.is_none() {
        unsafe { enumerator.GetDefaultAudioEndpoint(data_flow(flow), eConsole) }.map_err(|err| {
            EngineError::SourceUnavailable(format!("no default {flow:?} device: {err}"))
        })
    } else {
        device_from_id(&enumerator, pick.id.unwrap_or_default(), flow)
    }
}

fn negotiate_format(client: &IAudioClient, source: &CaptureSource) -> EngineResult<SourceFormat> {
    if matches!(source, CaptureSource::Application { .. }) {
        return Ok(SourceFormat {
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            bits_per_sample: 32,
            sample_kind: SampleKind::Float32,
        });
    }
    let mix = unsafe { client.GetMixFormat() }
        .map_err(|err| EngineError::backend(format!("GetMixFormat failed: {err}")))?;
    let parsed = parse_wave_format(mix);
    unsafe { CoTaskMemFree(Some(mix as *const _)) };
    parsed
}

fn initialize_client(
    client: &IAudioClient,
    format: &SourceFormat,
    source: &CaptureSource,
) -> EngineResult<()> {
    let wave = waveformat_from_source(format);
    let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if matches!(
        source,
        CaptureSource::SystemOutput { .. } | CaptureSource::Application { .. }
    ) {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }

    let result = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            REFTIMES_PER_SEC / 10,
            0,
            &wave,
            None,
        )
    };
    if result.is_ok() {
        return Ok(());
    }

    // Retry without autoconvert using the mix format already negotiated.
    let retry_flags = if matches!(
        source,
        CaptureSource::SystemOutput { .. } | CaptureSource::Application { .. }
    ) {
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK
    };
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            retry_flags,
            REFTIMES_PER_SEC / 10,
            0,
            &wave,
            None,
        )
    }
    .map_err(|err| EngineError::backend(format!("IAudioClient::Initialize failed: {err}")))
}

fn waveformat_from_source(format: &SourceFormat) -> WAVEFORMATEX {
    let block_align = format.channels * (format.bits_per_sample / 8);
    WAVEFORMATEX {
        wFormatTag: match format.sample_kind {
            SampleKind::Float32 => WAVE_FORMAT_IEEE_FLOAT as u16,
            _ => WAVE_FORMAT_PCM as u16,
        },
        nChannels: format.channels,
        nSamplesPerSec: format.sample_rate,
        nAvgBytesPerSec: format.sample_rate * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: format.bits_per_sample,
        cbSize: 0,
    }
}

fn parse_wave_format(ptr: *const WAVEFORMATEX) -> EngineResult<SourceFormat> {
    if ptr.is_null() {
        return Err(EngineError::backend("mix format pointer was null"));
    }
    let format = unsafe { *ptr };
    let mut kind = match format.wFormatTag as u32 {
        x if x == WAVE_FORMAT_IEEE_FLOAT => SampleKind::Float32,
        x if x == WAVE_FORMAT_PCM => match format.wBitsPerSample {
            16 => SampleKind::PcmI16,
            24 => SampleKind::PcmI24,
            32 => SampleKind::PcmI32,
            other => {
                return Err(EngineError::backend(format!(
                    "unsupported PCM bit depth {other}"
                )))
            }
        },
        _ => SampleKind::Float32,
    };
    if format.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
        let ext = unsafe { &*(ptr as *const WAVEFORMATEXTENSIBLE) };
        let sub = ext.SubFormat;
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            kind = SampleKind::Float32;
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            kind = match format.wBitsPerSample {
                16 => SampleKind::PcmI16,
                24 => SampleKind::PcmI24,
                32 => SampleKind::PcmI32,
                _ => SampleKind::Float32,
            };
        }
    }
    Ok(SourceFormat {
        sample_rate: format.nSamplesPerSec,
        channels: format.nChannels,
        bits_per_sample: format.wBitsPerSample,
        sample_kind: kind,
    })
}

fn sleep_interruptible(stop: &AtomicBool, millis: u64) {
    let steps = (millis / 50).max(1);
    for _ in 0..steps {
        if stop.load(Ordering::Acquire) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
