//! Event-driven WASAPI render loop for clip preview.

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
use crate::playback::{
    write_frames_as_device, PlaybackDeviceFormat, PlaybackStatus, SharedPlayhead,
};

use super::com::{create_enumerator, ComGuard};

const REFTIMES_PER_SEC: i64 = 10_000_000;

pub fn spawn_playback(
    playhead: Arc<SharedPlayhead>,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-playback".into())
        .spawn(move || {
            let mut backoff = 200u64;
            while !stop.load(Ordering::Acquire) {
                match run_playback_thread(playhead.clone(), stop.clone()) {
                    Ok(()) => break,
                    Err(err) => {
                        warn!(error = %err, backoff_ms = backoff, "preview playback interrupted; retrying");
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
        .map_err(|err| EngineError::backend(format!("failed to start playback thread: {err}")))
}

fn run_playback_thread(playhead: Arc<SharedPlayhead>, stop: Arc<AtomicBool>) -> EngineResult<()> {
    let _com = ComGuard::new()?;
    let enumerator = create_enumerator()?;
    let device =
        unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.map_err(|err| {
            EngineError::SourceUnavailable(format!("no default playback device: {err}"))
        })?;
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
    preroll(
        &client,
        &render,
        &playhead,
        &format,
        autoconvert,
        buffer_frames,
    )?;
    unsafe { client.Start() }
        .map_err(|err| EngineError::backend(format!("IAudioClient::Start failed: {err}")))?;

    info!(
        sample_rate = format.sample_rate,
        channels = format.channels,
        "WASAPI preview playback running"
    );

    let result = render_loop(
        &client,
        &render,
        event,
        &playhead,
        &stop,
        &format,
        autoconvert,
        buffer_frames,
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

fn preroll(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    playhead: &SharedPlayhead,
    format: &PlaybackDeviceFormat,
    autoconvert: bool,
    buffer_frames: u32,
) -> EngineResult<()> {
    write_available(client, render, playhead, format, autoconvert, buffer_frames)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_loop(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    event: HANDLE,
    playhead: &SharedPlayhead,
    stop: &AtomicBool,
    format: &PlaybackDeviceFormat,
    autoconvert: bool,
    buffer_frames: u32,
) -> EngineResult<()> {
    while !stop.load(Ordering::Acquire) {
        if playhead.status() != PlaybackStatus::Playing {
            break;
        }
        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // Timeout or a recoverable wait; still try to fill.
        }
        let finished =
            write_available(client, render, playhead, format, autoconvert, buffer_frames)?;
        if finished {
            playhead.set_status(PlaybackStatus::Stopped);
            break;
        }
    }
    Ok(())
}

fn write_available(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    playhead: &SharedPlayhead,
    format: &PlaybackDeviceFormat,
    autoconvert: bool,
    buffer_frames: u32,
) -> EngineResult<bool> {
    let padding = unsafe { client.GetCurrentPadding() }
        .map_err(|err| EngineError::backend(format!("GetCurrentPadding failed: {err}")))?;
    let available = buffer_frames.saturating_sub(padding);
    if available == 0 {
        return Ok(false);
    }

    let data = unsafe { render.GetBuffer(available) }.map_err(|err| {
        EngineError::backend(format!("IAudioRenderClient::GetBuffer failed: {err}"))
    })?;
    let mut stereo = vec![0.0f32; available as usize * CHANNELS as usize];
    let written = playhead.fill_buffer(&mut stereo);
    if autoconvert && format.channels == CHANNELS && format.float {
        let bytes = unsafe { std::slice::from_raw_parts_mut(data, stereo.len() * 4) };
        for (index, sample) in stereo.iter().enumerate() {
            let offset = index * 4;
            bytes[offset..offset + 4].copy_from_slice(&sample.to_le_bytes());
        }
    } else {
        let bytes_per_frame = format.channels as usize * (format.bits_per_sample as usize / 8);
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(data, available as usize * bytes_per_frame) };
        write_frames_as_device(
            &stereo,
            bytes,
            format.channels,
            format.bits_per_sample,
            format.float,
        );
    }
    unsafe { render.ReleaseBuffer(available, 0) }
        .map_err(|err| EngineError::backend(format!("ReleaseBuffer failed: {err}")))?;
    let reached_end = playhead.advance_frames(available as u64);
    Ok(reached_end
        || (written == 0 && playhead.position_frames() >= playhead.playback_end_frames()))
}

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
