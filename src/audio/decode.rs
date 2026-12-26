//! Decodes audio files into memory.

use std::{fs::File, io::Cursor, path::Path};

use anyhow::{Context, Result, bail};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error as SymphoniaError,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
};

use super::{Audio, Frame};

/// File extensions offered in the file picker and accepted by drag and drop.
pub const EXTENSIONS: &[&str] = &["mp3", "wav", "flac", "ogg", "oga", "m4a", "mp4", "aac", "aif", "aiff"];

/// Clips live in memory uncompressed, so very long files are refused.
const MAX_SECONDS: usize = 30 * 60;

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

pub fn decode_file(path: &Path) -> Result<Audio> {
    let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    decode(Box::new(file), path.extension().and_then(|e| e.to_str()))
}

pub fn decode_bytes(bytes: Vec<u8>, extension: Option<&str>) -> Result<Audio> {
    decode(Box::new(Cursor::new(bytes)), extension)
}

fn decode(source: Box<dyn MediaSource>, extension: Option<&str>) -> Result<Audio> {
    let stream = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = extension {
        hint.with_extension(extension);
    }

    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .context("unrecognised audio format")?;

    let track = format.default_track(TrackType::Audio).context("the file has no audio track")?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .context("the audio track has no codec information")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .context("unsupported audio codec")?;

    let mut rate = 0;
    let mut frames: Vec<Frame> = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) | Err(SymphoniaError::ResetRequired) => break,
            // Truncated downloads are common. Keep whatever was readable.
            Err(_) if !frames.is_empty() => break,
            Err(error) => return Err(error).context("cannot read audio data"),
        };
        if packet.track_id != track_id {
            continue;
        }

        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => continue,
            Err(error) => return Err(error).context("cannot decode audio data"),
        };

        let channels = buffer.spec().channels().count();
        let packet_rate = buffer.spec().rate();
        if channels == 0 || packet_rate == 0 {
            continue;
        }
        if rate == 0 {
            rate = packet_rate;
        } else if rate != packet_rate {
            bail!("the sample rate changes in the middle of the file");
        }

        buffer.copy_to_vec_interleaved(&mut interleaved);
        frames.extend(interleaved.chunks_exact(channels).map(to_stereo));

        if frames.len() > MAX_SECONDS * rate as usize {
            bail!("clips longer than {} minutes are not supported", MAX_SECONDS / 60);
        }
    }

    if frames.is_empty() {
        bail!("the file contains no audio");
    }
    frames.shrink_to_fit();
    Ok(Audio { frames, rate })
}

/// Keeps the front pair of a multichannel frame and doubles mono.
fn to_stereo(frame: &[f32]) -> Frame {
    match frame {
        [mono] => [*mono, *mono],
        [left, right, ..] => [*left, *right],
        [] => [0.0, 0.0],
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes a 16-bit PCM WAV file, so that tests need no binary fixtures.
    pub(crate) fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let block = channels * 2;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * u32::from(block)).to_le_bytes());
        bytes.extend(block.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for sample in samples {
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn decodes_mono_wav_to_stereo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mono.wav");
        write_wav(&path, 22_050, 1, &[16_384; 2_205]);

        let audio = decode_file(&path).unwrap();

        assert_eq!(audio.rate, 22_050);
        assert_eq!(audio.frames.len(), 2_205);
        assert!((audio.seconds() - 0.1).abs() < 1e-6);
        assert!(audio.frames.iter().all(|f| (f[0] - 0.5).abs() < 1e-3 && f[0] == f[1]));
    }

    #[test]
    fn keeps_left_and_right_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        let samples: Vec<i16> = (0..1000).flat_map(|_| [8_192, -8_192]).collect();
        write_wav(&path, 48_000, 2, &samples);

        let audio = decode_file(&path).unwrap();

        assert_eq!(audio.frames.len(), 1000);
        assert!((audio.frames[500][0] - 0.25).abs() < 1e-3);
        assert!((audio.frames[500][1] + 0.25).abs() < 1e-3);
    }

    #[test]
    fn rejects_files_that_are_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.mp3");
        std::fs::write(&path, "just some text").unwrap();
        assert!(decode_file(&path).is_err());
        assert!(decode_file(&dir.path().join("missing.wav")).is_err());
    }

    #[test]
    fn recognises_extensions_in_any_case() {
        assert!(is_supported(Path::new("a/Boom.MP3")));
        assert!(!is_supported(Path::new("a/readme.txt")));
        assert!(!is_supported(Path::new("mp3")));
    }
}
