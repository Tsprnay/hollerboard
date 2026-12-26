//! Real-time mixing for one output device.
//!
//! Code reachable from [`Mixer::render`] runs on the audio thread, so it must
//! not lock, allocate, free memory or perform I/O.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed},
};

use hollerboard_link::{interpolate, soft_clip};
use rtrb::Consumer;

use super::{Audio, Frame, mic::MicReader};

pub const MAX_VOICES: usize = 32;
/// Length of the ramp that prevents clicks on stop, pause and resume.
const FADE_SECONDS: f32 = 0.006;

/// An `f32` that can be shared with the audio thread.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Relaxed);
    }
}

/// Settings the UI changes while audio is running.
#[derive(Default)]
pub struct Controls {
    pub paused: AtomicBool,
    pub looped: AtomicBool,
    pub mic_muted: AtomicBool,
    pub mic_gain: AtomicF32,
}

impl Controls {
    pub fn effective_mic_gain(&self) -> f32 {
        if self.mic_muted.load(Relaxed) { 0.0 } else { self.mic_gain.get() }
    }
}

/// One press of a pad. Shared by every output that plays it.
///
/// The engine keeps an `Arc` to each playback until all voices have let go of
/// theirs, which guarantees that the audio thread never frees the clip.
pub struct Playback {
    pub id: u64,
    pub clip: u64,
    pub audio: Arc<Audio>,
    pub gain: f32,
    /// Current position in source frames, reported by the leading voice.
    pub position: AtomicUsize,
}

pub struct Voice {
    playback: Arc<Playback>,
    position: f64,
    fade: f32,
    stopping: bool,
    /// Exactly one voice of a playback reports the position.
    leads: bool,
}

impl Voice {
    pub fn new(playback: Arc<Playback>, leads: bool) -> Self {
        Self { playback, position: 0.0, fade: 1.0, stopping: false, leads }
    }

    fn sample(&self) -> Frame {
        let frames = &self.playback.audio.frames;
        let index = self.position as usize;
        let t = (self.position - index as f64) as f32;
        let at = |i: usize| frames.get(i).copied().unwrap_or_default();
        let (a, b, c, d) = (at(index.saturating_sub(1)), at(index), at(index + 1), at(index + 2));
        [0, 1].map(|side| interpolate(a[side], b[side], c[side], d[side], t))
    }
}

pub enum Command {
    Play(Voice),
    StopAll,
    Seek { playback: u64, frame: usize },
}

pub struct Mixer {
    commands: Consumer<Command>,
    controls: Arc<Controls>,
    volume: Arc<AtomicF32>,
    voices: Vec<Voice>,
    mic: Option<MicReader>,
    rate: u32,
}

impl Mixer {
    pub fn new(
        commands: Consumer<Command>,
        controls: Arc<Controls>,
        volume: Arc<AtomicF32>,
        mic: Option<MicReader>,
        rate: u32,
    ) -> Self {
        Self { commands, controls, volume, voices: Vec::with_capacity(MAX_VOICES), mic, rate }
    }

    #[cfg(windows)]
    pub fn is_idle(&self) -> bool {
        self.voices.is_empty()
    }

    /// Produces `count` stereo frames and hands each one to `write`.
    pub fn render(&mut self, count: usize, mut write: impl FnMut(usize, Frame)) {
        self.run_commands();

        let paused = self.controls.paused.load(Relaxed);
        let looped = self.controls.looped.load(Relaxed);
        let volume = self.volume.get();
        let mic_gain = self.controls.effective_mic_gain();
        let fade_step = 1.0 / (FADE_SECONDS * self.rate as f32);

        if let Some(mic) = &mut self.mic {
            mic.begin_block(self.rate, count);
        }

        for index in 0..count {
            let mut mix = [0.0; 2];
            for voice in &mut self.voices {
                let target = if paused || voice.stopping { 0.0 } else { 1.0 };
                voice.fade += (target - voice.fade).clamp(-fade_step, fade_step);
                if voice.fade <= 0.0 {
                    continue;
                }
                let audio = &voice.playback.audio;
                let length = audio.frames.len() as f64;
                if voice.position >= length {
                    if !looped {
                        continue;
                    }
                    voice.position %= length;
                }
                let gain = voice.playback.gain * volume * voice.fade;
                let [left, right] = voice.sample();
                mix[0] += left * gain;
                mix[1] += right * gain;
                voice.position += f64::from(audio.rate) / f64::from(self.rate);
            }
            if let Some(mic) = &mut self.mic {
                // Always read, so that the buffer keeps draining while muted.
                let sample = mic.next_sample() * mic_gain;
                mix[0] += sample;
                mix[1] += sample;
            }
            write(index, mix.map(soft_clip));
        }

        for voice in self.voices.iter().filter(|voice| voice.leads) {
            voice.playback.position.store(voice.position as usize, Relaxed);
        }
        self.voices.retain(|voice| {
            let ended = !looped && voice.position >= voice.playback.audio.frames.len() as f64;
            let stopped = voice.stopping && voice.fade <= 0.0;
            !ended && !stopped
        });
    }

    fn run_commands(&mut self) {
        while let Ok(command) = self.commands.pop() {
            match command {
                Command::Play(voice) => {
                    if self.voices.len() < MAX_VOICES {
                        self.voices.push(voice);
                    }
                }
                Command::StopAll => self.voices.iter_mut().for_each(|voice| voice.stopping = true),
                Command::Seek { playback, frame } => {
                    for voice in &mut self.voices {
                        if voice.playback.id == playback {
                            voice.position = frame as f64;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rtrb::{Producer, RingBuffer};

    use super::*;

    const RATE: u32 = 48_000;

    struct Rig {
        mixer: Mixer,
        commands: Producer<Command>,
        controls: Arc<Controls>,
        volume: Arc<AtomicF32>,
    }

    fn rig(mic: Option<MicReader>) -> Rig {
        let (commands, consumer) = RingBuffer::new(64);
        let controls = Arc::new(Controls { mic_gain: AtomicF32::new(1.0), ..Default::default() });
        let volume = Arc::new(AtomicF32::new(1.0));
        let mixer = Mixer::new(consumer, controls.clone(), volume.clone(), mic, RATE);
        Rig { mixer, commands, controls, volume }
    }

    fn playback(id: u64, level: f32, frames: usize, rate: u32) -> Arc<Playback> {
        Arc::new(Playback {
            id,
            clip: id,
            audio: Arc::new(Audio { frames: vec![[level, -level]; frames], rate }),
            gain: 1.0,
            position: AtomicUsize::new(0),
        })
    }

    impl Rig {
        fn play(&mut self, playback: &Arc<Playback>) {
            self.commands.push(Command::Play(Voice::new(playback.clone(), true))).ok().unwrap();
        }
        fn render(&mut self, count: usize) -> Vec<Frame> {
            let mut out = Vec::new();
            self.mixer.render(count, |_, frame| out.push(frame));
            out
        }
    }

    #[test]
    fn plays_to_the_end_and_releases_the_clip() {
        let mut rig = rig(None);
        let sound = playback(1, 0.5, 1000, RATE);
        rig.play(&sound);
        let out = rig.render(1200);
        assert_eq!(out[500], [0.5, -0.5]);
        assert_eq!(out[1100], [0.0, 0.0]);
        assert_eq!(Arc::strong_count(&sound), 1);
    }

    #[test]
    fn converts_the_sample_rate() {
        let mut rig = rig(None);
        let sound = playback(1, 0.5, 24_000, 24_000);
        rig.play(&sound);
        rig.render(24_000);
        assert_eq!(sound.position.load(Relaxed), 12_000);
    }

    #[test]
    fn mixes_voices_and_applies_volume() {
        let mut rig = rig(None);
        rig.play(&playback(1, 0.2, 1000, RATE));
        rig.play(&playback(2, 0.4, 1000, RATE));
        rig.volume.set(0.5);
        let out = rig.render(100);
        assert!((out[50][0] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn stop_fades_out_without_a_click() {
        let mut rig = rig(None);
        let sound = playback(1, 0.5, 48_000, RATE);
        rig.play(&sound);
        rig.render(100);
        rig.commands.push(Command::StopAll).ok().unwrap();
        let out = rig.render(1000);
        assert!(out.windows(2).all(|w| (w[0][0] - w[1][0]).abs() < 0.01));
        assert_eq!(out[999], [0.0, 0.0]);
        assert_eq!(Arc::strong_count(&sound), 1);
    }

    #[test]
    fn pause_keeps_the_position() {
        let mut rig = rig(None);
        let sound = playback(1, 0.5, 48_000, RATE);
        rig.play(&sound);
        rig.render(1000);
        rig.controls.paused.store(true, Relaxed);
        rig.render(1000);
        let paused_at = sound.position.load(Relaxed);
        assert_eq!(rig.render(1000)[500], [0.0, 0.0]);
        assert_eq!(sound.position.load(Relaxed), paused_at);
        rig.controls.paused.store(false, Relaxed);
        assert_eq!(rig.render(1000)[999], [0.5, -0.5]);
    }

    #[test]
    fn loops_and_seeks() {
        let mut rig = rig(None);
        let sound = playback(7, 0.5, 1000, RATE);
        rig.controls.looped.store(true, Relaxed);
        rig.play(&sound);
        rig.render(2500);
        assert_eq!(sound.position.load(Relaxed), 500);
        rig.commands.push(Command::Seek { playback: 7, frame: 900 }).ok().unwrap();
        rig.render(50);
        assert_eq!(sound.position.load(Relaxed), 950);
    }

    #[test]
    fn mute_silences_the_microphone_only() {
        let (mut producer, reader) = crate::audio::mic::channel(RATE);
        for _ in 0..20_000 {
            producer.push(0.25).unwrap();
        }
        let mut rig = rig(Some(reader));
        assert!((rig.render(480)[400][0] - 0.25).abs() < 1e-3);
        rig.controls.mic_muted.store(true, Relaxed);
        rig.play(&playback(1, 0.5, 48_000, RATE));
        assert!((rig.render(480)[400][0] - 0.5).abs() < 1e-3);
    }
}
