//! A lock-free channel from one writer (the app) to any number of readers
//! (one per microphone stream), placed in memory shared between processes.
//!
//! Readers run inside the Windows audio service, so they treat everything in
//! the shared block as untrusted.

mod dsp;
mod reader;
#[cfg(windows)]
mod section;

use std::sync::atomic::{
    AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

pub use dsp::{interpolate, soft_clip};
pub use reader::Reader;
#[cfg(windows)]
pub use section::{SECTION_FILE, Section, WriterLock};

pub type Frame = [f32; 2];

pub const RATE: u32 = 48_000;
const CAPACITY: usize = 1 << 15;

/// All fields are valid when zeroed, which is how the system hands out the memory.
#[repr(C)]
pub struct Shared {
    written: AtomicU64,
    mic_gain: AtomicU32,
    processed: AtomicU32,
    frames: [[AtomicU32; 2]; CAPACITY],
}

impl Shared {
    pub fn zeroed() -> Box<Self> {
        // SAFETY: every field is an atomic integer, for which zero is valid.
        unsafe { Box::new_zeroed().assume_init() }
    }

    /// Only one thread in one process may call this at a time.
    pub fn write(&self, frames: &[Frame]) {
        let mut index = self.written.load(Relaxed);
        for frame in frames {
            let slot = &self.frames[index as usize % CAPACITY];
            slot[0].store(frame[0].to_bits(), Relaxed);
            slot[1].store(frame[1].to_bits(), Relaxed);
            index = index.wrapping_add(1);
        }
        self.written.store(index, Release);
    }

    pub fn set_mic_gain(&self, gain: f32) {
        self.mic_gain.store(gain.to_bits(), Relaxed);
    }

    /// Grows while some program records from a microphone with the effect.
    pub fn processed(&self) -> u32 {
        self.processed.load(Relaxed)
    }

    fn written(&self) -> u64 {
        self.written.load(Acquire)
    }

    fn mic_gain(&self) -> f32 {
        sanitize(self.mic_gain.load(Relaxed), 4.0)
    }

    fn frame(&self, index: u64) -> Frame {
        let slot = &self.frames[index as usize % CAPACITY];
        [sanitize(slot[0].load(Relaxed), 1.0), sanitize(slot[1].load(Relaxed), 1.0)]
    }
}

fn sanitize(bits: u32, limit: f32) -> f32 {
    let value = f32::from_bits(bits);
    if value.is_finite() { value.clamp(-limit, limit) } else { 0.0 }
}
