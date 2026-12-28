//! Event-driven WASAPI render loop for the soundboard mixer.
//!
//! The selected output device is opened directly. This path never changes the
//! Windows default playback device.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::error::{EngineError, EngineResult};
use crate::format::{CHANNELS, SAMPLE_RATE};
use crate::playback::{write_frames_as_device, PlaybackDeviceFormat};
use crate::soundboard::SharedMixer;

use super::com::{create_enumerator, ComGuard};
use super::devices::device_from_id;
use crate::types::DeviceFlow;

const REFTIMES_PER_SEC: i64 = 10_000_000;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;

pub fn spawn_soundboard_playback(
    mixer: Arc<SharedMixer>,
    device_id: Option<String>,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-soundboard".into())
        .spawn(move || {
            let mut backoff = 200u64;
            while !stop.load(Ordering::Acquire) {
                match run_soundboard_thread(mixer.clone(), device_id.clone(), stop.clone()) {
                    Ok(()) => break,
                    Err(err) => {
                        warn!(error = %err, backoff_ms = backoff, "soundboard output interrupted; retrying");
                        let steps = (backoff / 50).max(1);
                        for _ in 0..steps {
                            if stop.load(Ordering::Acquire) {
                                return;
                            }
                            thread::sleep(std::time::Duration::from_millis(50));
                        }
                        backoff = (backoff.saturating_mul(2)).min(4_000);
                    }
                }
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start soundboard thread: {err}")))
}

fn run_soundboard_thread(
    mixer: Arc<SharedMixer>,
    device_id: Option<String>,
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
    write_available(
        &client,
        &render,
        &mixer,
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
        "WASAPI soundboard playback running"
    );

    let result = render_loop(
        &client,
        &render,
        event,
        &mixer,
        &stop,
        &format,
        autoconvert,
        buffer_frames,
        &mut stereo,
    );
    let _ = unsafe { client.Stop() };
    drop(event_guard);
    result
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
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(mix as *const _)) };
    retry.map_err(|err| EngineError::backend(format!("IAudioClient::Initialize failed: {err}")))?;
    Ok((format, false))
}

#[allow(clippy::too_many_arguments)]
fn render_loop(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    event: HANDLE,
    mixer: &SharedMixer,
    stop: &AtomicBool,
    format: &PlaybackDeviceFormat,
    autoconvert: bool,
    buffer_frames: u32,
    stereo: &mut [f32],
) -> EngineResult<()> {
    while !stop.load(Ordering::Acquire) {
        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // Timeout or a recoverable wait; still try to fill.
        }
        write_available(
            client,
            render,
            mixer,
            format,
            autoconvert,
            buffer_frames,
            stereo,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_available(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    mixer: &SharedMixer,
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
        // Buffer size is fixed after start; this path is unused in practice.
        return Err(EngineError::backend("soundboard mix buffer is too small"));
    }
    mixer.try_render_block(&mut stereo[..needed]);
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

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
