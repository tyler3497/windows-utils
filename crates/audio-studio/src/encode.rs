//! WAV and OGG Vorbis export.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use audio_engine::{CHANNELS, SAMPLE_RATE};
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use rusty_vorbis::{
    quality01_from_vorbis_q, Error as VorbisError, VorbisEncoder, VorbisEncoderConfig,
};

use crate::engine::{StudioError, StudioResult};
use crate::wav::write_wav_f32;

pub fn write_wav(path: &Path, samples: &[f32]) -> StudioResult<()> {
    write_wav_f32(path, samples)
}

pub fn write_ogg(path: &Path, samples: &[f32]) -> StudioResult<()> {
    let mut encoder = VorbisEncoder::new(VorbisEncoderConfig {
        quality: quality01_from_vorbis_q(4.0),
        ..Default::default()
    });
    encoder
        .push_pcm_f32(samples, CHANNELS, SAMPLE_RATE)
        .map_err(|err| StudioError::Message(format!("OGG encoder rejected PCM: {err}")))?;
    encoder.finish();

    let mut packets = Vec::new();
    loop {
        match encoder.next_packet() {
            Ok(packet) => packets.push(packet),
            Err(VorbisError::Eof) => break,
            Err(err) => {
                return Err(StudioError::Message(format!("OGG encode failed: {err}")));
            }
        }
    }
    if packets.len() < 3 {
        return Err(StudioError::Message(
            "OGG encoder did not produce Vorbis headers".into(),
        ));
    }

    let file = File::create(path).map_err(|err| {
        StudioError::Message(format!("could not create {}: {err}", path.display()))
    })?;
    let mut writer = PacketWriter::new(BufWriter::new(file));
    let serial = 0x57_55_41_53; // "WUAS"
    let last_index = packets.len() - 1;
    for (index, packet) in packets.into_iter().enumerate() {
        let info = if index == last_index {
            PacketWriteEndInfo::EndStream
        } else if index == 0 {
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        let granule = if index < 3 {
            0
        } else {
            packet.pts.max(0) as u64
        };
        writer
            .write_packet(packet.data, serial, info, granule)
            .map_err(|err| StudioError::Message(format!("OGG mux failed: {err}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::decode_file;

    #[test]
    fn wav_and_ogg_export_decode() {
        let dir = tempfile::tempdir().unwrap();
        let samples: Vec<f32> = (0..2_400)
            .flat_map(|frame| {
                let value = (frame as f32 / 2_400.0) * 0.3;
                [value, -value]
            })
            .collect();
        let wav = dir.path().join("export.wav");
        let ogg = dir.path().join("export.ogg");
        write_wav(&wav, &samples).unwrap();
        write_ogg(&ogg, &samples).unwrap();
        let wav_decoded = decode_file(&wav).unwrap();
        assert_eq!(wav_decoded.samples.len(), samples.len());
        let ogg_decoded = decode_file(&ogg).unwrap();
        assert!(ogg_decoded.samples.len() > 500);
    }
}
