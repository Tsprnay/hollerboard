//! Carries microphone audio from the capture callback to the output callback.
//!
//! The two devices run on separate clocks, possibly at different sample rates.
//! [`MicReader`] resamples, and nudges its speed to hold the buffer near a
//! target fill level, so the delay neither grows nor runs dry over time.

use hollerboard_link::interpolate;
use rtrb::{Consumer, Producer, RingBuffer};

/// Delay kept in the buffer to absorb scheduling jitter.
const TARGET_SECONDS: f64 = 0.03;
const CAPACITY_SECONDS: f64 = 0.5;
/// The largest speed change used to follow clock drift. Inaudible for speech.
const MAX_CORRECTION: f64 = 0.005;

pub fn channel(input_rate: u32) -> (Producer<f32>, MicReader) {
    let rate = f64::from(input_rate);
    let (producer, consumer) = RingBuffer::new((rate * CAPACITY_SECONDS) as usize);
    let reader = MicReader {
        consumer,
        rate,
        target: rate * TARGET_SECONDS,
        history: [0.0; 4],
        phase: 0.0,
        step: 1.0,
        flowing: false,
    };
    (producer, reader)
}

pub struct MicReader {
    consumer: Consumer<f32>,
    rate: f64,
    target: f64,
    history: [f32; 4],
    phase: f64,
    step: f64,
    flowing: bool,
}

impl MicReader {
    /// Updates the resampling speed. Call once per output block.
    pub fn begin_block(&mut self, output_rate: u32, block_frames: usize) {
        let ratio = self.rate / f64::from(output_rate);
        // The block about to be rendered must be covered on top of the margin.
        let target = self.target + block_frames as f64 * ratio;
        let fill = self.consumer.slots() as f64;

        if !self.flowing {
            self.flowing = fill >= target;
        }
        // After a stall, drop the backlog instead of lagging behind for minutes.
        if fill > target * 4.0 {
            for _ in 0..(fill - target) as usize {
                let _ = self.consumer.pop();
            }
        }

        let error = (self.consumer.slots() as f64 - target) / target;
        self.step = ratio * (1.0 + (error * 0.01).clamp(-MAX_CORRECTION, MAX_CORRECTION));
    }

    pub fn next_sample(&mut self) -> f32 {
        if !self.flowing {
            return 0.0;
        }
        self.phase += self.step;
        while self.phase >= 1.0 {
            let Ok(sample) = self.consumer.pop() else {
                self.flowing = false;
                self.phase = 0.0;
                self.history = [0.0; 4];
                return 0.0;
            };
            self.history.rotate_left(1);
            self.history[3] = sample;
            self.phase -= 1.0;
        }
        let [a, b, c, d] = self.history;
        interpolate(a, b, c, d, self.phase as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulates both devices for `seconds` and returns the output and the final fill.
    fn run(input_rate: u32, true_input_rate: f64, output_rate: u32, seconds: f64) -> (Vec<f32>, usize) {
        const BLOCK: usize = 480;
        let (mut producer, mut reader) = channel(input_rate);
        let mut output = Vec::new();
        let mut captured = 0u64;
        let blocks = (seconds * f64::from(output_rate) / BLOCK as f64) as usize;
        for block in 1..=blocks {
            let now = (block * BLOCK) as f64 / f64::from(output_rate);
            while (captured as f64) < now * true_input_rate {
                let t = captured as f32 / input_rate as f32;
                let _ = producer.push((t * 440.0 * std::f32::consts::TAU).sin() * 0.5);
                captured += 1;
            }
            reader.begin_block(output_rate, BLOCK);
            output.extend((0..BLOCK).map(|_| reader.next_sample()));
        }
        let fill = reader.consumer.slots();
        (output, fill)
    }

    #[test]
    fn is_silent_without_input() {
        let (_producer, mut reader) = channel(48_000);
        reader.begin_block(48_000, 480);
        assert!((0..480).all(|_| reader.next_sample() == 0.0));
    }

    #[test]
    fn resamples_without_dropouts() {
        let (output, _) = run(44_100, 44_100.0, 48_000, 5.0);
        // A 440 Hz sine crosses zero 880 times a second, a dropout adds or removes crossings.
        let tail = &output[output.len() - 96_000..];
        let crossings = tail.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        assert!((1740..=1780).contains(&crossings), "{crossings} crossings");
        assert!(tail.iter().all(|s| s.abs() < 0.51));
    }

    #[test]
    fn follows_clock_drift() {
        for drift in [0.999, 1.001] {
            let (_, fill) = run(48_000, 48_000.0 * drift, 48_000, 120.0);
            let milliseconds = fill as f64 / 48.0;
            assert!((5.0..80.0).contains(&milliseconds), "drift {drift}: {milliseconds} ms buffered");
        }
    }
}
