//! WASAPI microphone capture and optional monitor render for the mixer.
//!
//! Capture converts the selected input to 48 kHz stereo and writes a lock-free
//! ring. The mixer thread never changes the Windows default device.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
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
use crate::mixer::{MixerShared, MixerStatus};
use crate::playback::{write_frames_as_device, PlaybackDeviceFormat};
use crate::types::DeviceFlow;

use super::com::{create_enumerator, ComGuard};
use super::devices::device_from_id;

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const REFTIMES_PER_SEC: i64 = 10_000_000;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;
const BACKOFF_START_MS: u64 = 200;
const BACKOFF_MAX_MS: u64 = 4_000;

pub fn spawn_mixer_capture(
    device_id: Option<String>,
    shared: Arc<MixerShared>,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-mixer-mic".into())
        .spawn(move || {
            if let Err(err) = run_capture_with_retry(device_id, shared.clone(), stop) {
                warn!(error = %err, "mixer microphone capture exited");
                shared.set_status(MixerStatus::DeviceDisconnected);
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start mixer mic thread: {err}")))
}

pub fn spawn_mixer_monitor(
    device_id: Option<String>,
    shared: Arc<MixerShared>,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-mixer-monitor".into())
        .spawn(move || {
            let mut backoff = BACKOFF_START_MS;
            while !stop.load(Ordering::Acquire) {
                match run_monitor_thread(device_id.clone(), shared.clone(), stop.clone()) {
                    Ok(()) => return,
                    Err(err) => {
                        warn!(error = %err, backoff_ms = backoff, "mixer monitor interrupted; retrying");
                        if matches!(err, EngineError::DeviceDisconnected) {
                            shared.set_status(MixerStatus::DeviceDisconnected);
                        } else {
                            shared.set_status(MixerStatus::Error);
                        }
                        sleep_interruptible(&stop, backoff);
                        backoff = (backoff.saturating_mul(2)).min(BACKOFF_MAX_MS);
                    }
                }
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start mixer monitor thread: {err}")))
}

fn run_capture_with_retry(
    device_id: Option<String>,
    shared: Arc<MixerShared>,
    stop: Arc<AtomicBool>,
) -> EngineResult<()> {
    let _com = ComGuard::new()?;
    let mut backoff = BACKOFF_START_MS;
    while !stop.load(Ordering::Acquire) {
        match open_and_capture(device_id.as_deref(), &shared, &stop) {
            Ok(()) => return Ok(()),
            Err(err) => {
                warn!(error = %err, backoff_ms = backoff, "mixer mic interrupted; retrying");
                shared.set_status(MixerStatus::DeviceDisconnected);
                sleep_interruptible(&stop, backoff);
                backoff = (backoff.saturating_mul(2)).min(BACKOFF_MAX_MS);
            }
        }
    }
    Ok(())
}

fn open_and_capture(
    device_id: Option<&str>,
    shared: &MixerShared,
    stop: &AtomicBool,
) -> EngineResult<()> {
    let enumerator = create_enumerator()?;
    let device =
        match device_id.filter(|id| !id.is_empty()) {
            Some(id) => device_from_id(&enumerator, id, DeviceFlow::Capture)?,
            None => unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.map_err(
                |err| EngineError::SourceUnavailable(format!("no default microphone: {err}")),
            )?,
        };
    let client: IAudioClient =
        unsafe { device.Activate(windows::Win32::System::Com::CLSCTX_ALL, None) }
            .map_err(|err| EngineError::backend(format!("IAudioClient activate failed: {err}")))?;
    let format = negotiate_capture_format(&client)?;
    initialize_capture_client(&client, &format)?;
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
        sample_rate = format.sample_rate,
        channels = format.channels,
        device = device_id.unwrap_or("default"),
        "mixer microphone capture running"
    );
    shared.set_status(MixerStatus::Running);

    let max_frames = unsafe { client.GetBufferSize() }.unwrap_or(2048) as usize;
    let src_channels = format.channels.max(1) as usize;
    let mut decode = vec![0.0f32; max_frames.saturating_mul(src_channels).max(2)];
    let mut stereo = vec![0.0f32; max_frames.saturating_mul(2).max(2)];
    let mut converted = vec![0.0f32; max_output_samples(max_frames, format.sample_rate).max(4)];
    let mut silent = vec![0u8; max_frames.saturating_mul(format.bytes_per_frame()).max(4)];
    let mut resampler = LinearResampler::new(format.sample_rate, SAMPLE_RATE);

    let result = loop {
        if stop.load(Ordering::Acquire) {
            break Ok(());
        }
        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // Timeout or recoverable wait; still poll packets.
        }
        if let Err(err) = drain_capture_packets(
            &capture,
            &format,
            shared,
            &mut decode,
            &mut stereo,
            &mut converted,
            &mut silent,
            &mut resampler,
        ) {
            break Err(err);
        }
    };

    let _ = unsafe { client.Stop() };
    drop(event_guard);
    result
}

#[allow(clippy::too_many_arguments)]
fn drain_capture_packets(
    capture: &IAudioCaptureClient,
    format: &SourceFormat,
    shared: &MixerShared,
    decode: &mut Vec<f32>,
    stereo: &mut Vec<f32>,
    converted: &mut Vec<f32>,
    silent: &mut Vec<u8>,
    resampler: &mut LinearResampler,
) -> EngineResult<()> {
    loop {
        let packet = unsafe { capture.GetNextPacketSize() }.map_err(|err| {
            if err.code().0 == AUDCLNT_E_DEVICE_INVALIDATED {
                EngineError::DeviceDisconnected
            } else {
                EngineError::backend(format!("GetNextPacketSize failed: {err}"))
            }
        })?;
        if packet == 0 {
            break;
        }
        let mut data = std::ptr::null_mut();
        let mut frames = 0u32;
        let mut flags = 0u32;
        unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.map_err(
            |err| {
                if err.code().0 == AUDCLNT_E_DEVICE_INVALIDATED {
                    EngineError::DeviceDisconnected
                } else {
                    EngineError::backend(format!("IAudioCaptureClient::GetBuffer failed: {err}"))
                }
            },
        )?;
        let frames = frames as usize;
        let src_channels = format.channels.max(1) as usize;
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
        let written = convert_packet(*format, bytes, decode, stereo, resampler, converted);
        if written > 0 {
            let _ = shared.push_mic_frames(&converted[..written]);
        }
        unsafe { capture.ReleaseBuffer(frames as u32) }
            .map_err(|err| EngineError::backend(format!("ReleaseBuffer failed: {err}")))?;
    }
    Ok(())
}

fn negotiate_capture_format(client: &IAudioClient) -> EngineResult<SourceFormat> {
    let mix = unsafe { client.GetMixFormat() }
        .map_err(|err| EngineError::backend(format!("GetMixFormat failed: {err}")))?;
    let parsed = unsafe { parse_wave_format(mix) };
    unsafe { CoTaskMemFree(Some(mix as *const _)) };
    parsed
}

fn initialize_capture_client(client: &IAudioClient, format: &SourceFormat) -> EngineResult<()> {
    let requested = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: format.channels,
        nSamplesPerSec: format.sample_rate,
        nAvgBytesPerSec: format.sample_rate * u32::from(format.channels) * 4,
        nBlockAlign: format.channels * 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let init = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            REFTIMES_PER_SEC / 10,
            0,
            &requested,
            None,
        )
    };
    if init.is_ok() {
        return Ok(());
    }
    let mix = unsafe { client.GetMixFormat() }
        .map_err(|err| EngineError::backend(format!("GetMixFormat failed: {err}")))?;
    let retry = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            REFTIMES_PER_SEC / 10,
            0,
            mix,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(mix as *const _)) };
    retry.map_err(|err| EngineError::backend(format!("IAudioClient::Initialize failed: {err}")))
}

fn run_monitor_thread(
    device_id: Option<String>,
    shared: Arc<MixerShared>,
    stop: Arc<AtomicBool>,
) -> EngineResult<()> {
    let _com = ComGuard::new()?;
    let enumerator = create_enumerator()?;
    let device = match device_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => device_from_id(&enumerator, id, DeviceFlow::Render)?,
        None => {
            unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.map_err(|err| {
                EngineError::SourceUnavailable(format!("no default playback device: {err}"))
            })?
        }
    };
    let client: IAudioClient =
        unsafe { device.Activate(windows::Win32::System::Com::CLSCTX_ALL, None) }
            .map_err(|err| EngineError::backend(format!("IAudioClient activate failed: {err}")))?;
    let (format, autoconvert) = initialize_render_client(&client)?;
    let render: IAudioRenderClient = unsafe { client.GetService() }
        .map_err(|err| EngineError::backend(format!("IAudioRenderClient failed: {err}")))?;
    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|err| EngineError::backend(format!("CreateEventW failed: {err}")))?;
    let event_guard = EventHandle(event);
    unsafe { client.SetEventHandle(event) }
        .map_err(|err| EngineError::backend(format!("SetEventHandle failed: {err}")))?;
    let buffer_frames = unsafe { client.GetBufferSize() }.unwrap_or(2048);
    let mut stereo = vec![0.0f32; buffer_frames as usize * CHANNELS as usize];
    write_monitor_available(
        &client,
        &render,
        &shared,
        &format,
        autoconvert,
        buffer_frames,
        &mut stereo,
    )?;
    unsafe { client.Start() }
        .map_err(|err| EngineError::backend(format!("IAudioClient::Start failed: {err}")))?;
    info!(
        sample_rate = format.sample_rate,
        channels = format.channels,
        device = device_id.as_deref().unwrap_or("default"),
        "mixer monitor render running"
    );

    while !stop.load(Ordering::Acquire) {
        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // Timeout or recoverable wait.
        }
        write_monitor_available(
            &client,
            &render,
            &shared,
            &format,
            autoconvert,
            buffer_frames,
            &mut stereo,
        )?;
    }
    let _ = unsafe { client.Stop() };
    drop(event_guard);
    Ok(())
}

fn initialize_render_client(client: &IAudioClient) -> EngineResult<(PlaybackDeviceFormat, bool)> {
    let requested = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: CHANNELS,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * u32::from(CHANNELS) * 4,
        nBlockAlign: CHANNELS * 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let init = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            REFTIMES_PER_SEC / 10,
            0,
            &requested,
            None,
        )
    };
    if init.is_ok() {
        return Ok((
            PlaybackDeviceFormat {
                sample_rate: SAMPLE_RATE,
                channels: CHANNELS,
                bits_per_sample: 32,
                float: true,
            },
            true,
        ));
    }
    let mix = unsafe { client.GetMixFormat() }
        .map_err(|err| EngineError::backend(format!("GetMixFormat failed: {err}")))?;
    let parsed = unsafe { *mix };
    let format = PlaybackDeviceFormat {
        sample_rate: parsed.nSamplesPerSec,
        channels: parsed.nChannels,
        bits_per_sample: parsed.wBitsPerSample,
        float: parsed.wBitsPerSample == 32,
    };
    let retry = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            REFTIMES_PER_SEC / 10,
            0,
            mix,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(mix as *const _)) };
    retry.map_err(|err| EngineError::backend(format!("IAudioClient::Initialize failed: {err}")))?;
    Ok((format, false))
}

#[allow(clippy::too_many_arguments)]
fn write_monitor_available(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    shared: &MixerShared,
    format: &PlaybackDeviceFormat,
    autoconvert: bool,
    buffer_frames: u32,
    stereo: &mut [f32],
) -> EngineResult<()> {
    let padding = match unsafe { client.GetCurrentPadding() } {
        Ok(padding) => padding,
        Err(err) if err.code().0 == AUDCLNT_E_DEVICE_INVALIDATED => {
            return Err(EngineError::DeviceDisconnected);
        }
        Err(err) => {
            return Err(EngineError::backend(format!(
                "GetCurrentPadding failed: {err}"
            )));
        }
    };
    let available = buffer_frames.saturating_sub(padding);
    if available == 0 {
        return Ok(());
    }
    let data = unsafe { render.GetBuffer(available) }.map_err(|err| {
        if err.code().0 == AUDCLNT_E_DEVICE_INVALIDATED {
            EngineError::DeviceDisconnected
        } else {
            EngineError::backend(format!("IAudioRenderClient::GetBuffer failed: {err}"))
        }
    })?;
    let needed = available as usize * CHANNELS as usize;
    if stereo.len() < needed {
        return Err(EngineError::backend("mixer monitor buffer is too small"));
    }
    shared.pop_monitor_frames(&mut stereo[..needed]);
    if autoconvert && format.channels == CHANNELS && format.float {
        let bytes = unsafe { std::slice::from_raw_parts_mut(data, needed * 4) };
        for (index, sample) in stereo[..needed].iter().enumerate() {
            let offset = index * 4;
            bytes[offset..offset + 4].copy_from_slice(&sample.to_le_bytes());
        }
    } else {
        let bytes_per_frame = format.channels as usize * (format.bits_per_sample as usize / 8);
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(data, available as usize * bytes_per_frame) };
        write_frames_as_device(
            &stereo[..needed],
            bytes,
            format.channels,
            format.bits_per_sample,
            format.float,
        );
    }
    unsafe { render.ReleaseBuffer(available, 0) }
        .map_err(|err| EngineError::backend(format!("ReleaseBuffer failed: {err}")))?;
    Ok(())
}

unsafe fn parse_wave_format(ptr: *const WAVEFORMATEX) -> EngineResult<SourceFormat> {
    if ptr.is_null() {
        return Err(EngineError::backend("mix format pointer was null"));
    }
    let format = *ptr;
    let format_tag = format.wFormatTag;
    let bits_per_sample = format.wBitsPerSample;
    let sample_kind = if format_tag == WAVE_FORMAT_IEEE_FLOAT as u16 {
        SampleKind::Float32
    } else if format_tag == WAVE_FORMAT_PCM as u16 {
        match bits_per_sample {
            16 => SampleKind::PcmI16,
            24 => SampleKind::PcmI24,
            32 => SampleKind::PcmI32,
            other => {
                return Err(EngineError::backend(format!(
                    "unsupported PCM bits per sample: {other}"
                )))
            }
        }
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE {
        let extensible = ptr as *const WAVEFORMATEXTENSIBLE;
        let sub = (*extensible).SubFormat;
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            SampleKind::Float32
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            match bits_per_sample {
                16 => SampleKind::PcmI16,
                24 => SampleKind::PcmI24,
                32 => SampleKind::PcmI32,
                other => {
                    return Err(EngineError::backend(format!(
                        "unsupported extensible PCM bits: {other}"
                    )))
                }
            }
        } else {
            return Err(EngineError::backend("unsupported WASAPI mix format"));
        }
    } else {
        return Err(EngineError::backend(format!(
            "unsupported WASAPI format tag {format_tag}"
        )));
    };
    Ok(SourceFormat {
        sample_rate: format.nSamplesPerSec,
        channels: format.nChannels,
        bits_per_sample,
        sample_kind,
    })
}

fn sleep_interruptible(stop: &AtomicBool, millis: u64) {
    let steps = (millis / 50).max(1);
    for _ in 0..steps {
        if stop.load(Ordering::Acquire) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(50));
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
