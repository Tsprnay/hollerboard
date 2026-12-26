use std::sync::atomic::Ordering::Relaxed;

use crate::{CAPACITY, Frame, RATE, Shared, interpolate, soft_clip};

/// Delay behind the writer that absorbs scheduling jitter.
const TARGET_SECONDS: f64 = 0.03;
/// The largest speed change used to follow clock drift.
const MAX_CORRECTION: f64 = 0.005;
const GAIN_RAMP_SECONDS: f32 = 0.01;

/// Mixes the app's sound into microphone audio.
///
/// While the app is not running, the voice passes through unchanged.
pub struct Reader {
    ratio: f64,
    gain_step: f32,
    channels: usize,
    position: u64,
    phase: f64,
    flowing: bool,
    gain: f32,
}

impl Reader {
    pub fn new(shared: &Shared, rate: u32, channels: usize) -> Self {
        Self {
            ratio: f64::from(RATE) / f64::from(rate.max(1)),
            gain_step: 1.0 / (GAIN_RAMP_SECONDS * rate.max(1) as f32),
            channels: channels.max(1),
            position: shared.written(),
            phase: 0.0,
            flowing: false,
            gain: 1.0,
        }
    }

    /// Returns `false` if there was nothing to do and the buffer is untouched.
    pub fn mix(&mut self, shared: &Shared, voice: &mut [f32]) -> bool {
        shared.processed.fetch_add(1, Relaxed);
        let block = (voice.len() / self.channels) as f64 * self.ratio;
        let step = self.synchronize(shared.written(), block);
        if !self.flowing && self.gain == 1.0 {
            return false;
        }

        let end = shared.written();
        for frame in voice.chunks_exact_mut(self.channels) {
            let sound = self.next(shared, end, step);
            let target = if self.flowing { shared.mic_gain() } else { 1.0 };
            self.gain += (target - self.gain).clamp(-self.gain_step, self.gain_step);
            for sample in frame.iter_mut() {
                *sample *= self.gain;
            }
            match frame {
                [mono] => *mono = soft_clip(*mono + (sound[0] + sound[1]) * 0.5),
                [left, right, ..] => {
                    *left = soft_clip(*left + sound[0]);
                    *right = soft_clip(*right + sound[1]);
                }
                [] => {}
            }
        }
        true
    }

    /// Finds the place to read from and returns the resampling step for one block.
    fn synchronize(&mut self, written: u64, block: f64) -> f64 {
        let target = f64::from(RATE) * TARGET_SECONDS + block;
        let mut available = written.wrapping_sub(self.position);
        if available > u64::MAX / 2 {
            self.position = written;
            self.flowing = false;
            available = 0;
        }
        let late = available as usize > CAPACITY / 2 || available as f64 > target * 4.0;
        if available as f64 >= target && (!self.flowing || late) {
            self.position = written.wrapping_sub(target as u64);
            self.phase = 0.0;
            self.flowing = true;
            available = target as u64;
        }
        let error = (available as f64 - target) / target;
        self.ratio * (1.0 + (error * 0.01).clamp(-MAX_CORRECTION, MAX_CORRECTION))
    }

    fn next(&mut self, shared: &Shared, end: u64, step: f64) -> Frame {
        if !self.flowing {
            return [0.0; 2];
        }
        if end.wrapping_sub(self.position) <= 3 {
            self.flowing = false;
            self.position = end;
            return [0.0; 2];
        }
        let [a, b, c, d] = [0, 1, 2, 3].map(|offset| shared.frame(self.position.wrapping_add(offset)));
        let t = self.phase as f32;
        self.phase += step;
        let whole = self.phase as u64;
        self.position = self.position.wrapping_add(whole);
        self.phase -= whole as f64;
        [0, 1].map(|side| interpolate(a[side], b[side], c[side], d[side], t))
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    const TONE: f32 = 440.0;

    struct Rig {
        shared: Box<Shared>,
        sent: u64,
        clock: f64,
    }

    impl Rig {
        fn new() -> Self {
            let shared = Shared::zeroed();
            shared.set_mic_gain(1.0);
            Self { shared, sent: 0, clock: 0.0 }
        }

        /// Lets `seconds` pass for a writer whose clock runs at `speed`.
        fn advance(&mut self, seconds: f64, speed: f64) {
            self.clock += seconds * speed * f64::from(RATE);
            while (self.sent as f64) < self.clock {
                let sample = (self.sent as f32 % 48_000.0 / RATE as f32 * TONE * TAU).sin() * 0.5;
                self.shared.write(&[[sample, -sample]]);
                self.sent += 1;
            }
        }
    }

    fn crossings(samples: &[f32]) -> usize {
        samples.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    }

    #[test]
    fn voice_is_untouched_without_the_app() {
        let shared = Shared::zeroed();
        let mut reader = Reader::new(&shared, 48_000, 1);
        let mut voice = [0.95, -1.2, f32::MIN_POSITIVE];
        assert!(!reader.mix(&shared, &mut voice));
        assert_eq!(voice, [0.95, -1.2, f32::MIN_POSITIVE]);
        assert_eq!(shared.processed(), 1);
    }

    #[test]
    fn sound_arrives_at_any_rate_and_drift() {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            for speed in [0.999, 1.0, 1.001] {
                let mut rig = Rig::new();
                let mut reader = Reader::new(&rig.shared, rate, 2);
                let block = rate as usize / 100;
                let mut left = Vec::new();
                for _ in 0..3000 {
                    rig.advance(0.01, speed);
                    let mut voice = vec![0.0; block * 2];
                    reader.mix(&rig.shared, &mut voice);
                    left.extend(voice.iter().step_by(2));
                }
                let second = &left[left.len() - rate as usize..];
                let count = crossings(second);
                assert!((876..=884).contains(&count), "{rate} Hz, speed {speed}: {count} crossings");
            }
        }
    }

    #[test]
    fn mixes_voice_with_sound_and_applies_gain() {
        let shared = Shared::zeroed();
        shared.set_mic_gain(0.5);
        let mut reader = Reader::new(&shared, 48_000, 2);
        let mut voice = [0.0; 960];
        for _ in 0..20 {
            shared.write(&[[0.25, -0.25]; 480]);
            voice = [0.4; 960];
            reader.mix(&shared, &mut voice);
        }
        assert!((voice[958] - 0.45).abs() < 1e-3, "{}", voice[958]);
        assert!((voice[959] + 0.05).abs() < 1e-3, "{}", voice[959]);
    }

    #[test]
    fn a_crashed_app_does_not_leave_the_microphone_muted() {
        let shared = Shared::zeroed();
        shared.set_mic_gain(0.0);
        let mut reader = Reader::new(&shared, 48_000, 1);
        let mut voice = [0.0; 480];
        for _ in 0..20 {
            shared.write(&[[0.0; 2]; 480]);
            voice = [0.4; 480];
            reader.mix(&shared, &mut voice);
        }
        assert_eq!(voice[479], 0.0);
        for _ in 0..10 {
            voice = [0.4; 480];
            reader.mix(&shared, &mut voice);
        }
        assert_eq!(voice, [0.4; 480]);
    }

    #[test]
    fn survives_garbage_in_shared_memory() {
        let shared = Shared::zeroed();
        let mut reader = Reader::new(&shared, 48_000, 2);
        shared.set_mic_gain(f32::NAN);
        for frame in &shared.frames {
            frame[0].store(f32::INFINITY.to_bits(), Relaxed);
            frame[1].store(f32::NAN.to_bits(), Relaxed);
        }
        for written in [100_000, 5, u64::MAX, 3, u64::MAX / 2, 200_000] {
            shared.written.store(written, Relaxed);
            let mut voice = [0.5; 960];
            reader.mix(&shared, &mut voice);
            assert!(voice.iter().all(|sample| sample.is_finite() && sample.abs() <= 1.0));
        }
    }
}
