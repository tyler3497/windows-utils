//! WAV export for saved instant-replay clips.

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

use audio_engine::{CHANNELS, SAMPLE_RATE};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::engine::{StudioError, StudioResult};

pub fn write_wav_i16(path: &Path, samples: &[f32]) -> StudioResult<()> {
    let spec = WavSpec {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let file = File::create(path).map_err(|err| StudioError::Message(err.to_string()))?;
    let mut writer = WavWriter::new(BufWriter::new(file), spec)
        .map_err(|err| StudioError::Message(err.to_string()))?;
    for sample in samples {
        let clipped = sample.clamp(-1.0, 1.0);
        let value = (clipped * 32767.0).round() as i16;
        writer
            .write_sample(value)
            .map_err(|err| StudioError::Message(err.to_string()))?;
    }
    writer
        .finalize()
        .map_err(|err| StudioError::Message(err.to_string()))?;
    Ok(())
}

pub fn write_wav_f32(path: &Path, samples: &[f32]) -> StudioResult<()> {
    let spec = WavSpec {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let file = File::create(path).map_err(|err| StudioError::Message(err.to_string()))?;
    let mut writer = WavWriter::new(BufWriter::new(file), spec)
        .map_err(|err| StudioError::Message(err.to_string()))?;
    for sample in samples {
        writer
            .write_sample(*sample)
            .map_err(|err| StudioError::Message(err.to_string()))?;
    }
    writer
        .finalize()
        .map_err(|err| StudioError::Message(err.to_string()))?;
    Ok(())
}

pub fn read_wav_f32(path: &Path) -> StudioResult<(u32, u16, Vec<f32>)> {
    let file = File::open(path).map_err(|err| StudioError::Message(err.to_string()))?;
    let mut reader = WavReader::new(BufReader::new(file))
        .map_err(|err| StudioError::Message(err.to_string()))?;
    let spec = reader.spec();
    let samples = match spec.sample_format {
        SampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| sample.map_err(|err| StudioError::Message(err.to_string())))
            .collect::<StudioResult<Vec<_>>>()?,
        SampleFormat::Int => reader
            .samples::<i16>()
            .map(|sample| {
                sample
                    .map(|value| f32::from(value) / 32768.0)
                    .map_err(|err| StudioError::Message(err.to_string()))
            })
            .collect::<StudioResult<Vec<_>>>()?,
    };
    Ok((spec.sample_rate, spec.channels, samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_i16_round_trip() {
        let dir = std::env::temp_dir().join("windows-utils-wav-i16");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("roundtrip-i16.wav");
        let samples = vec![0.0f32, 0.5, -0.5, 0.25];
        write_wav_i16(&path, &samples).unwrap();
        let (rate, channels, read) = read_wav_f32(&path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(channels, CHANNELS);
        assert_eq!(read.len(), samples.len());
        for (a, b) in samples.iter().zip(read.iter()) {
            assert!((a - b).abs() < 0.001, "{a} vs {b}");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wav_f32_round_trip() {
        let dir = std::env::temp_dir().join("windows-utils-wav-f32");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("roundtrip-f32.wav");
        let samples = vec![0.125f32, -0.75, 0.0, 0.9];
        write_wav_f32(&path, &samples).unwrap();
        let (rate, channels, read) = read_wav_f32(&path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(channels, CHANNELS);
        assert_eq!(read, samples);
        let _ = std::fs::remove_file(&path);
    }
}
