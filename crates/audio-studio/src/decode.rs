//! Import decoding into the uniform 48 kHz stereo f32 format.

use std::fs::File;
use std::path::Path;

use audio_engine::{mix_to_stereo, CHANNELS, SAMPLE_RATE};
use rubato::{FftFixedIn, Resampler};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::engine::{StudioError, StudioResult};

/// Decoded clip in the internal format, plus the source stream properties.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub samples: Vec<f32>,
    pub source_sample_rate: u32,
    pub source_channels: u16,
}

/// Decode WAV, MP3, OGG, FLAC, or AAC/M4A into 48 kHz stereo f32.
pub fn decode_file(path: &Path) -> StudioResult<DecodedAudio> {
    let file = File::open(path)
        .map_err(|err| StudioError::Message(format!("could not open {}: {err}", path.display())))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| StudioError::Message(format!("unsupported audio format: {err}")))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| {
            StudioError::Message("the file does not contain a supported audio track".into())
        })?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|err| StudioError::Message(format!("could not create decoder: {err}")))?;

    let mut interleaved = Vec::new();
    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(SAMPLE_RATE);
    let mut channels = track
        .codec_params
        .channels
        .map(|channels| channels.count() as u16)
        .unwrap_or(CHANNELS);

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                return Err(StudioError::Message(
                    "the audio stream changed mid-file and cannot be decoded".into(),
                ));
            }
            Err(err) => {
                return Err(StudioError::Message(format!("decode failed: {err}")));
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                channels = spec.channels.count() as u16;
                let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buffer.copy_interleaved_ref(decoded);
                interleaved.extend_from_slice(buffer.samples());
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(err) => {
                return Err(StudioError::Message(format!("decode failed: {err}")));
            }
        }
    }

    if interleaved.is_empty() {
        return Err(StudioError::Message(
            "the audio file did not contain any samples".into(),
        ));
    }

    let stereo = to_stereo(&interleaved, channels);
    let samples = if sample_rate == SAMPLE_RATE {
        stereo
    } else {
        resample_stereo(&stereo, sample_rate, SAMPLE_RATE)?
    };

    Ok(DecodedAudio {
        samples,
        source_sample_rate: sample_rate,
        source_channels: channels,
    })
}

fn to_stereo(interleaved: &[f32], channels: u16) -> Vec<f32> {
    if channels == CHANNELS {
        return interleaved.to_vec();
    }
    let frames = interleaved.len() / channels.max(1) as usize;
    let mut stereo = vec![0.0f32; frames * 2];
    mix_to_stereo(interleaved, channels, &mut stereo);
    stereo
}

fn resample_stereo(input: &[f32], from_rate: u32, to_rate: u32) -> StudioResult<Vec<f32>> {
    let frames = input.len() / 2;
    if frames == 0 {
        return Ok(Vec::new());
    }
    let chunk = 1024usize;
    let mut resampler =
        FftFixedIn::<f32>::new(from_rate as usize, to_rate as usize, chunk, 2, 2)
            .map_err(|err| StudioError::Message(format!("resampler init failed: {err}")))?;

    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for frame in 0..frames {
        left.push(input[frame * 2]);
        right.push(input[frame * 2 + 1]);
    }

    let mut output_l = Vec::new();
    let mut output_r = Vec::new();
    let mut offset = 0usize;
    while offset < frames {
        let needed = resampler.input_frames_next();
        if offset + needed <= frames {
            let wave_in = [
                &left[offset..offset + needed],
                &right[offset..offset + needed],
            ];
            let resampled = resampler
                .process(&wave_in, None)
                .map_err(|err| StudioError::Message(format!("resample failed: {err}")))?;
            output_l.extend_from_slice(&resampled[0]);
            output_r.extend_from_slice(&resampled[1]);
            offset += needed;
        } else {
            let remain_l = &left[offset..];
            let remain_r = &right[offset..];
            let wave_in = [remain_l, remain_r];
            let resampled = resampler
                .process_partial(Some(&wave_in), None)
                .map_err(|err| StudioError::Message(format!("resample failed: {err}")))?;
            output_l.extend_from_slice(&resampled[0]);
            output_r.extend_from_slice(&resampled[1]);
            offset = frames;
        }
    }
    // Flush delay line.
    if let Ok(resampled) = resampler.process_partial::<&[f32]>(None, None) {
        output_l.extend_from_slice(&resampled[0]);
        output_r.extend_from_slice(&resampled[1]);
    }

    let delay = resampler.output_delay();
    let mut interleaved = Vec::with_capacity(output_l.len().saturating_sub(delay) * 2);
    for (left, right) in output_l.iter().skip(delay).zip(output_r.iter().skip(delay)) {
        interleaved.push(*left);
        interleaved.push(*right);
    }
    Ok(interleaved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::write_ogg;
    use crate::wav::write_wav_f32;

    fn tone(frames: usize, rate: u32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = (std::f32::consts::TAU * 440.0 * frame as f32 / rate as f32).sin() * 0.4;
            samples.push(value);
            samples.push(value * 0.5);
        }
        samples
    }

    #[test]
    fn wav_import_round_trip_keeps_internal_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let samples = tone(4_800, SAMPLE_RATE);
        write_wav_f32(&path, &samples).unwrap();
        let decoded = decode_file(&path).unwrap();
        assert_eq!(decoded.samples.len(), samples.len());
        for (a, b) in decoded.samples.iter().zip(samples.iter()) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn ogg_export_then_symphonia_import_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.ogg");
        let samples = tone(4_800, SAMPLE_RATE);
        write_ogg(&path, &samples).unwrap();
        let decoded = decode_file(&path).unwrap();
        assert!(decoded.samples.len() > 1_000);
        let peak = decoded
            .samples
            .iter()
            .fold(0.0f32, |acc, sample| acc.max(sample.abs()));
        assert!(
            peak > 0.05,
            "decoded OGG should contain the tone, peak={peak}"
        );
    }
}
