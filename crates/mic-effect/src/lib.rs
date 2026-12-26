//! An audio processing object (APO), loaded by the Windows audio service into
//! the signal path of a microphone.
//!
//! See <https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture>.
#![cfg(windows)]

mod aggregate;
mod effect;
mod exports;

pub use effect::{CLSID, COPYRIGHT, FRIENDLY_NAME, INTERFACE};
