//! WASAPI shared-mode render into a selected virtual cable endpoint.
//!
//! The cable device is opened by id. This path never changes the Windows
//! default playback or recording device.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioClient, IAudioRenderClient, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::drift::DriftBuffer;
use crate::error::{EngineError, EngineResult};
use crate::format::{LinearResampler, CHANNELS, SAMPLE_RATE};
use crate::playback::PlaybackDeviceFormat;
use crate::types::DeviceFlow;
use crate::virtual_mic::{
    needed_source_samples, render_period, sleep_interruptible, MixedTapSource,
    VirtualMicSharedHandle, VIRTUAL_MIC_BACKOFF_MAX_MS, VIRTUAL_MIC_BACKOFF_START_MS,
};

use super::com::{create_enumerator, ComGuard};
use super::devices::device_from_id;

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const REFTIMES_PER_SEC: i64 = 10_000_000;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;

pub fn spawn_virtual_mic_render(
    device_id: String,
    source: Arc<dyn MixedTapSource>,
    shared: VirtualMicSharedHandle,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("wasapi-virtual-mic".into())
        .spawn(move || {
            if let Err(err) = run_with_retry(device_id, source, shared.clone(), stop) {
                warn!(error = %err, "virtual microphone render exited");
                if matches!(err, EngineError::DeviceDisconnected) {
                    shared.set_disconnected();
                } else {
                    shared.set_error();
                }
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start virtual mic thread: {err}")))
}

fn run_with_retry(
    device_id: String,
    source: Arc<dyn MixedTapSource>,
    shared: VirtualMicSharedHandle,
    stop: Arc<AtomicBool>,
) -> EngineResult<()> {
    let _com = ComGuard::new()?;
    let mut backoff = VIRTUAL_MIC_BACKOFF_START_MS;
    while !stop.load(Ordering::Acquire) {
        match open_and_render(&device_id, source.as_ref(), &shared, &stop) {
            Ok(()) => return Ok(()),
            Err(EngineError::DeviceDisconnected) => {
                warn!(
                    backoff_ms = backoff,
                    "virtual cable disconnected; waiting to reconnect"
                );
                shared.set_disconnected();
                sleep_interruptible(&stop, backoff);
                backoff = (backoff.saturating_mul(2)).min(VIRTUAL_MIC_BACKOFF_MAX_MS);
            }
            Err(err) => {
                warn!(error = %err, backoff_ms = backoff, "virtual mic render interrupted; retrying");
                shared.set_error();
                sleep_interruptible(&stop, backoff);
                backoff = (backoff.saturating_mul(2)).min(VIRTUAL_MIC_BACKOFF_MAX_MS);
            }
        }
    }
    Ok(())
}

fn open_and_render(
    device_id: &str,
    source: &dyn MixedTapSource,
    shared: &VirtualMicSharedHandle,
    stop: &AtomicBool,
) -> EngineResult<()> {
    let enumerator = create_enumerator()?;
    let device = device_from_id(&enumerator, device_id, DeviceFlow::Render)?;
    let client: IAudioClient =
        unsafe { device.Activate(windows::Win32::System::Com::CLSCTX_ALL, None) }
            .map_err(|err| EngineError::backend(format!("IAudioClient activate failed: {err}")))?;
    let format = initialize_render_client(&client)?;
    shared.set_device_rate(format.sample_rate);
    let render: IAudioRenderClient = unsafe { client.GetService() }
        .map_err(|err| EngineError::backend(format!("IAudioRenderClient failed: {err}")))?;
    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|err| EngineError::backend(format!("CreateEventW failed: {err}")))?;
    let event_guard = EventHandle(event);
    unsafe { client.SetEventHandle(event) }
        .map_err(|err| EngineError::backend(format!("SetEventHandle failed: {err}")))?;

    let buffer_frames = unsafe { client.GetBufferSize() }.unwrap_or(2048) as usize;
    let src_samples = needed_source_samples(buffer_frames, format.sample_rate).max(8);
    let out_frames = buffer_frames
        .saturating_mul(format.sample_rate.max(1) as usize)
        .saturating_div(SAMPLE_RATE as usize)
        .saturating_add(8)
        .max(buffer_frames);
    let mut tap_scratch = vec![0.0f32; src_samples.max(buffer_frames * CHANNELS as usize)];
    let mut stereo_48k = vec![0.0f32; src_samples];
    let mut stereo_out = vec![0.0f32; out_frames * CHANNELS as usize];
    let mut drift = DriftBuffer::new();
    let mut resampler = LinearResampler::new(SAMPLE_RATE, format.sample_rate);

    // Prefill the drift buffer so the first periods do not underrun.
    source.pull_or_silence(&mut tap_scratch);
    drift.push(&tap_scratch);

    write_available(
        &client,
        &render,
        source,
        shared,
        &format,
        buffer_frames,
        &mut drift,
        &mut resampler,
        &mut tap_scratch,
        &mut stereo_48k,
        &mut stereo_out,
    )?;
    unsafe { client.Start() }
        .map_err(|err| EngineError::backend(format!("IAudioClient::Start failed: {err}")))?;
    shared.set_streaming(true);
    info!(
        sample_rate = format.sample_rate,
        channels = format.channels,
        device = device_id,
        "virtual microphone WASAPI render running"
    );

    let result = loop {
        if stop.load(Ordering::Acquire) {
            break Ok(());
        }
        let wait = unsafe { WaitForSingleObject(event, 200) };
        if wait != WAIT_OBJECT_0 && wait.0 != 0x0000_0102 {
            // Timeout or recoverable wait; still try to fill.
        }
        if let Err(err) = write_available(
            &client,
            &render,
            source,
            shared,
            &format,
            buffer_frames,
            &mut drift,
            &mut resampler,
            &mut tap_scratch,
            &mut stereo_48k,
            &mut stereo_out,
        ) {
            break Err(err);
        }
    };

    let _ = unsafe { client.Stop() };
    drop(event_guard);
    result
}

fn initialize_render_client(client: &IAudioClient) -> EngineResult<PlaybackDeviceFormat> {
    let mix = unsafe { client.GetMixFormat() }
        .map_err(|err| EngineError::backend(format!("GetMixFormat failed: {err}")))?;
    let parsed = unsafe { parse_device_format(mix) }?;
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
    Ok(parsed)
}

#[allow(clippy::too_many_arguments)]
fn write_available(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    source: &dyn MixedTapSource,
    shared: &VirtualMicSharedHandle,
    format: &PlaybackDeviceFormat,
    buffer_frames: usize,
    drift: &mut DriftBuffer,
    resampler: &mut LinearResampler,
    tap_scratch: &mut [f32],
    stereo_48k: &mut [f32],
    stereo_out: &mut [f32],
) -> EngineResult<()> {
    let padding = match unsafe { client.GetCurrentPadding() } {
        Ok(padding) => padding as usize,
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
    let data = unsafe { render.GetBuffer(available as u32) }.map_err(|err| {
        if err.code().0 == AUDCLNT_E_DEVICE_INVALIDATED {
            EngineError::DeviceDisconnected
        } else {
            EngineError::backend(format!("IAudioRenderClient::GetBuffer failed: {err}"))
        }
    })?;
    let bytes_per_frame =
        format.channels.max(1) as usize * (format.bits_per_sample.max(8) as usize / 8);
    let bytes = unsafe { std::slice::from_raw_parts_mut(data, available * bytes_per_frame) };
    let needed = needed_source_samples(available, format.sample_rate);
    if tap_scratch.len() < needed {
        // Scratch was sized for the full buffer; a larger request should not happen.
        return Err(EngineError::backend(
            "virtual mic scratch buffer is too small",
        ));
    }
    let tap_len = needed
        .max(available * CHANNELS as usize)
        .min(tap_scratch.len());
    let (written, peak, rms) = render_period(
        source,
        drift,
        resampler,
        *format,
        available,
        &mut tap_scratch[..tap_len],
        stereo_48k,
        stereo_out,
        bytes,
    );
    unsafe { render.ReleaseBuffer(available as u32, 0) }
        .map_err(|err| EngineError::backend(format!("ReleaseBuffer failed: {err}")))?;
    shared.store_meter(peak, rms);
    shared.add_frames(written as u64);
    Ok(())
}

unsafe fn parse_device_format(ptr: *const WAVEFORMATEX) -> EngineResult<PlaybackDeviceFormat> {
    if ptr.is_null() {
        return Err(EngineError::backend("mix format pointer was null"));
    }
    let format = *ptr;
    let format_tag = format.wFormatTag;
    let bits_per_sample = format.wBitsPerSample;
    let float = if format_tag == WAVE_FORMAT_IEEE_FLOAT as u16 {
        true
    } else if format_tag == WAVE_FORMAT_PCM as u16 {
        false
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE {
        let extensible = ptr as *const WAVEFORMATEXTENSIBLE;
        let sub = (*extensible).SubFormat;
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            true
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            false
        } else {
            return Err(EngineError::backend("unsupported WASAPI mix format"));
        }
    } else {
        return Err(EngineError::backend(format!(
            "unsupported WASAPI format tag {format_tag}"
        )));
    };
    Ok(PlaybackDeviceFormat {
        sample_rate: format.nSamplesPerSec,
        channels: format.nChannels,
        bits_per_sample,
        float,
    })
}

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
