//! Everything that touches sound: decoding, mixing and device I/O.

pub mod decode;
pub mod devices;
pub mod engine;
#[cfg_attr(windows, allow(dead_code))]
pub mod mic;
pub mod mixer;

pub use hollerboard_link::Frame;

/// A fully decoded clip.
#[derive(Debug)]
pub struct Audio {
    pub frames: Vec<Frame>,
    pub rate: u32,
}

impl Audio {
    pub fn seconds(&self) -> f32 {
        self.frames.len() as f32 / self.rate as f32
    }

    pub fn size_in_bytes(&self) -> usize {
        self.frames.len() * size_of::<Frame>()
    }
}
