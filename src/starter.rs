//! A few sounds to begin with, made by `scripts/make_sounds.py`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

macro_rules! sounds {
    ($($file:literal => $name:literal,)*) => {
        &[$(($name, concat!($file, ".flac"), include_bytes!(concat!("../assets/sounds/", $file, ".flac")))),*]
    };
}

const SOUNDS: &[(&str, &str, &[u8])] = sounds! {
    "airhorn" => "Air horn",
    "rimshot" => "Rimshot",
    "sad_trombone" => "Sad trombone",
    "drum_roll" => "Drum roll",
    "fanfare" => "Fanfare",
    "applause" => "Applause",
    "correct" => "Correct",
    "wrong" => "Wrong",
    "level_up" => "Level up",
    "boing" => "Boing",
    "scratch" => "Record scratch",
    "crickets" => "Crickets",
};

/// Writes the sounds into `folder` and returns their names and paths.
pub fn write(folder: &Path) -> Result<Vec<(&'static str, PathBuf)>> {
    fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let write = |(name, file, bytes): &(&'static str, &str, &[u8])| {
        let path = folder.join(file);
        fs::write(&path, bytes).with_context(|| format!("cannot write {}", path.display()))?;
        Ok((*name, path))
    };
    SOUNDS.iter().map(write).collect()
}

#[cfg(test)]
mod tests {
    use crate::audio::decode::decode_file;

    #[test]
    fn every_sound_plays() {
        let folder = tempfile::tempdir().unwrap();
        for (name, path) in super::write(folder.path()).unwrap() {
            let audio = decode_file(&path).unwrap();
            let peak = audio.frames.iter().fold(0.0f32, |peak, frame| peak.max(frame[0].abs()));
            assert!((0.5..6.0).contains(&audio.seconds()), "{name}");
            assert!((0.2..=1.0).contains(&peak), "{name}");
        }
    }
}
