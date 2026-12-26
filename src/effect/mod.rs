//! Adds sounds to a real microphone through the Windows audio effect.

pub mod setup;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hollerboard_link::{Frame, RATE, SECTION_FILE, Section, WriterLock};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};

use crate::audio::mixer::{Controls, Mixer};

const PERIOD: Duration = Duration::from_millis(5);
/// Silence sent after a sound, so that the end of it is not cut off.
const TAIL: u32 = 100;
/// After a longer pause, such as sleep mode, the missed sound is skipped.
const MAX_CATCH_UP: usize = RATE as usize / 5;

/// Renders sound at the pace of the clock and hands it to the effect.
pub struct EffectWriter {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl EffectWriter {
    pub fn start(mixer: Mixer, controls: Arc<Controls>) -> Result<Self> {
        let lock = WriterLock::acquire().context("another copy of Hollerboard is running")?;
        let section = Section::open(&section_path()?).context("cannot reach the microphone effect")?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::Builder::new().name("microphone".into()).spawn(move || {
            let _lock = lock;
            // SAFETY: changes only the priority of this thread.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
            run(mixer, &section, &controls, &stopped);
        })?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for EffectWriter {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn section_path() -> Result<PathBuf> {
    Ok(setup::library_folder()?.join(SECTION_FILE))
}

fn run(mut mixer: Mixer, section: &Section, controls: &Controls, stop: &AtomicBool) {
    let mut quiet_periods = TAIL;
    let mut buffer: Vec<Frame> = vec![[0.0; 2]; MAX_CATCH_UP];
    let mut start = Instant::now();
    let mut rendered = 0u64;

    while !stop.load(Relaxed) {
        let due = (start.elapsed().as_secs_f64() * f64::from(RATE)) as u64 - rendered;
        let count = (due as usize).min(MAX_CATCH_UP);
        if due as usize > MAX_CATCH_UP {
            start = Instant::now();
            rendered = 0;
        } else {
            rendered += due;
        }
        mixer.render(count, |index, frame| buffer[index] = frame);
        // With nothing to add, the voice passes through untouched and the disk stays idle.
        let gain = controls.effective_mic_gain();
        quiet_periods = if mixer.is_idle() && gain == 1.0 { quiet_periods.saturating_add(1) } else { 0 };
        if quiet_periods < TAIL {
            section.set_mic_gain(gain);
            section.write(&buffer[..count]);
        }
        thread::sleep(PERIOD);
    }
}

/// Records from a microphone for a moment to see whether Windows runs the effect.
pub fn verify(device_id: &str) -> bool {
    open_microphone(device_id).is_some_and(|_stream| wait_until_active(Duration::from_secs(3)))
}

pub fn opens(device_id: &str) -> bool {
    open_microphone(device_id).is_some()
}

/// The audio service may have just been restarted, so the first attempts may fail.
fn open_microphone(device_id: &str) -> Option<cpal::Stream> {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Some(stream) = record(device_id) {
            return Some(stream);
        }
        thread::sleep(Duration::from_millis(250));
    }
    None
}

fn record(device_id: &str) -> Option<cpal::Stream> {
    let device = cpal::default_host().device_by_id(&device_id.parse().ok()?)?;
    let config = device.default_input_config().ok()?;
    let format = config.sample_format();
    let stream = device.build_input_stream_raw(config.config(), format, |_, _| {}, |_| {}, None).ok()?;
    stream.play().ok()?;
    Some(stream)
}

fn wait_until_active(timeout: Duration) -> bool {
    let Some(section) = section_path().ok().and_then(|path| Section::open(&path).ok()) else { return false };
    let deadline = Instant::now() + timeout;
    let first = section.processed();
    while Instant::now() < deadline {
        if section.processed() != first {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}
