//! Owns the audio streams and turns UI actions into mixer commands.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use anyhow::{Context, Result, anyhow, bail};
use cpal::{
    BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Producer, RingBuffer};
use serde::{Deserialize, Serialize};

use super::{
    Audio,
    devices::{DeviceList, cable_family, describe},
    mic::{self, MicReader},
    mixer::{AtomicF32, Command, Controls, Mixer, Playback, Voice},
};

#[cfg(windows)]
use crate::{audio::devices::DeviceInfo, effect::EffectWriter};

/// Who hears a sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    #[default]
    Everyone,
    OnlyMe,
    OnlyOthers,
}

impl Route {
    fn monitor(self) -> bool {
        self != Self::OnlyOthers
    }
    fn virtual_mic(self) -> bool {
        self != Self::OnlyMe
    }
}

/// State of one audio connection, for display.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    /// Holds the name of the connected device.
    Running(String),
    Failed(String),
}

const CABLE_BUFFERS_PER_SECOND: u32 = 25;

type Failure = Arc<Mutex<Option<String>>>;

enum Sink {
    Device {
        _stream: Stream,
    },
    #[cfg(windows)]
    Effect {
        _writer: EffectWriter,
    },
}

struct Output {
    commands: Producer<Command>,
    failure: Failure,
    _sink: Sink,
}

struct Input {
    failure: Failure,
    _stream: Stream,
}

pub struct Engine {
    host: cpal::Host,
    pub controls: Arc<Controls>,
    pub monitor_volume: Arc<AtomicF32>,
    pub virtual_mic_volume: Arc<AtomicF32>,
    pub monitor_status: Status,
    pub virtual_mic_status: Status,
    pub mic_status: Status,
    monitor: Option<Output>,
    virtual_mic: Option<Output>,
    mic: Option<Input>,
    playbacks: Vec<Arc<Playback>>,
    next_id: u64,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            host: cpal::default_host(),
            controls: Arc::new(Controls { mic_gain: AtomicF32::new(1.0), ..Default::default() }),
            monitor_volume: Arc::new(AtomicF32::new(1.0)),
            virtual_mic_volume: Arc::new(AtomicF32::new(1.0)),
            monitor_status: Status::Off,
            virtual_mic_status: Status::Off,
            mic_status: Status::Off,
            monitor: None,
            virtual_mic: None,
            mic: None,
            playbacks: Vec::new(),
            next_id: 1,
        }
    }

    pub fn scan_devices(&self) -> DeviceList {
        DeviceList::scan(&self.host)
    }

    /// Opens the user's own speakers. `None` selects the system default.
    pub fn connect_monitor(&mut self, id: Option<&str>) {
        self.monitor = None;
        self.monitor_status = match self.open_monitor(id) {
            Ok((output, name)) => {
                self.monitor = Some(output);
                Status::Running(name)
            }
            Err(error) => Status::Failed(format!("{error:#}")),
        };
    }

    /// Sends sound to every microphone that has the effect.
    #[cfg(windows)]
    pub fn connect_effect(&mut self, microphones: String) {
        self.virtual_mic = None;
        self.virtual_mic_status = Status::Off;
        self.mic_status = Status::Off;
        if microphones.is_empty() {
            return;
        }
        let (commands, consumer) = RingBuffer::new(64);
        let volume = self.virtual_mic_volume.clone();
        let mixer = Mixer::new(consumer, self.controls.clone(), volume, None, hollerboard_link::RATE);
        match EffectWriter::start(mixer, self.controls.clone()) {
            Ok(writer) => {
                let sink = Sink::Effect { _writer: writer };
                self.virtual_mic = Some(Output { commands, failure: Failure::default(), _sink: sink });
                self.virtual_mic_status = Status::Running(microphones.clone());
                self.mic_status = Status::Running(microphones);
            }
            Err(error) => self.virtual_mic_status = Status::Failed(format!("{error:#}")),
        }
    }

    #[cfg(windows)]
    pub fn default_microphone(&self) -> Option<DeviceInfo> {
        self.host.default_input_device().as_ref().and_then(describe)
    }

    /// Opens the virtual cable and, if `mic_enabled`, the real microphone that is mixed into it.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn connect_virtual_mic(&mut self, output: Option<&str>, mic_enabled: bool, input: Option<&str>) {
        self.virtual_mic = None;
        self.mic = None;
        self.virtual_mic_status = Status::Off;
        self.mic_status = Status::Off;
        let Some(output) = output else { return };

        let mut reader = None;
        if mic_enabled {
            match self.open_mic(input, output) {
                Ok((stream, mic_reader, name)) => {
                    self.mic = Some(stream);
                    self.mic_status = Status::Running(name);
                    reader = Some(mic_reader);
                }
                Err(error) => self.mic_status = Status::Failed(format!("{error:#}")),
            }
        }

        let opened = self
            .output_device(Some(output))
            .and_then(|device| self.open_output(&device, self.virtual_mic_volume.clone(), reader));
        match opened {
            Ok((stream, name)) => {
                self.virtual_mic = Some(stream);
                self.virtual_mic_status = Status::Running(name);
            }
            Err(error) => {
                self.mic = None;
                self.mic_status = Status::Off;
                self.virtual_mic_status = Status::Failed(format!("{error:#}"));
            }
        }
    }

    /// Plays a clip. Returns `false` if no output for this route is connected.
    pub fn play(&mut self, clip: u64, audio: Arc<Audio>, gain: f32, route: Route, overlap: bool) -> bool {
        if !overlap {
            self.stop();
        }
        self.controls.paused.store(false, Relaxed);

        let playback =
            Arc::new(Playback { id: self.next_id, clip, audio, gain, position: AtomicUsize::new(0) });
        self.next_id += 1;

        let targets = [
            self.monitor.as_mut().filter(|_| route.monitor()),
            self.virtual_mic.as_mut().filter(|_| route.virtual_mic()),
        ];
        let mut started = false;
        for output in targets.into_iter().flatten() {
            let voice = Voice::new(playback.clone(), !started);
            started |= output.commands.push(Command::Play(voice)).is_ok();
        }
        if started {
            self.playbacks.push(playback);
        }
        started
    }

    pub fn stop(&mut self) {
        self.broadcast(|| Command::StopAll);
    }

    /// Moves the most recent playback to `fraction` of its length.
    pub fn seek(&mut self, fraction: f32) {
        let Some(current) = self.playbacks.last() else { return };
        let last_frame = current.audio.frames.len().saturating_sub(1);
        let frame = (last_frame as f32 * fraction.clamp(0.0, 1.0)) as usize;
        let playback = current.id;
        current.position.store(frame, Relaxed);
        self.broadcast(|| Command::Seek { playback, frame });
    }

    fn broadcast(&mut self, command: impl Fn() -> Command) {
        for output in [&mut self.monitor, &mut self.virtual_mic].into_iter().flatten() {
            let _ = output.commands.push(command());
        }
    }

    pub fn playbacks(&self) -> &[Arc<Playback>] {
        &self.playbacks
    }

    /// Forgets finished playbacks and picks up stream failures. Call regularly.
    pub fn update(&mut self) {
        // A count of one means that every voice is gone.
        self.playbacks.retain(|playback| Arc::strong_count(playback) > 1);

        if let Some(message) = self.monitor.as_ref().and_then(|output| take(&output.failure)) {
            self.monitor = None;
            self.monitor_status = Status::Failed(message);
        }
        if let Some(message) = self.virtual_mic.as_ref().and_then(|output| take(&output.failure)) {
            self.virtual_mic = None;
            self.mic = None;
            self.mic_status = Status::Off;
            self.virtual_mic_status = Status::Failed(message);
        }
        if let Some(message) = self.mic.as_ref().and_then(|input| take(&input.failure)) {
            self.mic = None;
            self.mic_status = Status::Failed(message);
        }
    }

    fn output_device(&self, id: Option<&str>) -> Result<cpal::Device> {
        match id {
            Some(id) => self
                .host
                .device_by_id(&id.parse().map_err(|_| anyhow!("invalid device id"))?)
                .context("the device is not connected"),
            None => self.host.default_output_device().context("no output device found"),
        }
    }

    fn open_monitor(&self, id: Option<&str>) -> Result<(Output, String)> {
        self.open_output(&self.output_device(id)?, self.monitor_volume.clone(), None)
    }

    fn open_output(
        &self,
        device: &cpal::Device,
        volume: Arc<AtomicF32>,
        mic: Option<MicReader>,
    ) -> Result<(Output, String)> {
        let name = describe(device).context("the device has no name")?.name;
        let supported = device.default_output_config()?;
        let mut config = supported.config();
        if cfg!(windows) && cable_family(&name).is_some() {
            // Virtual cables on Windows wake their clients up to one period late.
            config.buffer_size = BufferSize::Fixed(config.sample_rate / CABLE_BUFFERS_PER_SECOND);
        }
        let (commands, consumer) = RingBuffer::new(64);
        let mixer = Mixer::new(consumer, self.controls.clone(), volume, mic, config.sample_rate);
        let failure = Failure::default();
        let report = reporter(&failure);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => output_stream::<f32>(device, config, mixer, report),
            SampleFormat::I16 => output_stream::<i16>(device, config, mixer, report),
            SampleFormat::I32 => output_stream::<i32>(device, config, mixer, report),
            other => bail!("unsupported sample format {other}"),
        }?;
        stream.play()?;
        Ok((Output { commands, failure, _sink: Sink::Device { _stream: stream } }, name))
    }

    #[cfg_attr(windows, allow(dead_code))]
    fn open_mic(&self, id: Option<&str>, output: &str) -> Result<(Input, MicReader, String)> {
        let device = match id {
            Some(id) => self
                .host
                .device_by_id(&id.parse().map_err(|_| anyhow!("invalid device id"))?)
                .context("the device is not connected")?,
            None => self.host.default_input_device().context("no microphone found")?,
        };
        let name = describe(&device).context("the device has no name")?.name;

        let output_name = self.output_device(Some(output)).ok().and_then(|device| describe(&device));
        let family = cable_family(&name);
        if family.is_some() && family == output_name.and_then(|info| cable_family(&info.name)) {
            bail!("\"{name}\" is the other end of the virtual cable, choose your real microphone");
        }

        let supported = device.default_input_config()?;
        let config = supported.config();
        let (producer, reader) = mic::channel(config.sample_rate);
        let failure = Failure::default();
        let report = reporter(&failure);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => input_stream::<f32>(&device, config, producer, report),
            SampleFormat::I16 => input_stream::<i16>(&device, config, producer, report),
            SampleFormat::I32 => input_stream::<i32>(&device, config, producer, report),
            other => bail!("unsupported sample format {other}"),
        }?;
        stream.play()?;
        Ok((Input { failure, _stream: stream }, reader, name))
    }
}

fn take(failure: &Failure) -> Option<String> {
    failure.lock().ok()?.take()
}

/// Builds an error callback that records errors which end the stream.
fn reporter(failure: &Failure) -> impl FnMut(cpal::Error) + Send + 'static {
    let failure = failure.clone();
    move |error| {
        let harmless =
            matches!(error.kind(), ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied);
        if !harmless && let Ok(mut slot) = failure.lock() {
            *slot = Some(error.to_string());
        }
    }
}

fn output_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut mixer: Mixer,
    report: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream> {
    let channels = usize::from(config.channels).max(1);
    let render = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        mixer.render(data.len() / channels, |index, [left, right]| {
            let frame = &mut data[index * channels..][..channels];
            match frame {
                [mono] => *mono = T::from_sample((left + right) * 0.5),
                [first, second, rest @ ..] => {
                    *first = T::from_sample(left);
                    *second = T::from_sample(right);
                    rest.fill(T::EQUILIBRIUM);
                }
                [] => {}
            }
        });
    };
    Ok(device.build_output_stream(config, render, report, None)?)
}

#[cfg_attr(windows, allow(dead_code))]
fn input_stream<T: SizedSample>(
    device: &cpal::Device,
    config: StreamConfig,
    mut producer: Producer<f32>,
    report: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let capture = move |data: &[T], _: &cpal::InputCallbackInfo| {
        for frame in data.chunks_exact(channels) {
            // Interfaces put a microphone on either channel, so take the louder
            // one. Averaging would halve the volume of a one-sided signal.
            let sample = frame
                .iter()
                .take(2)
                .map(|&sample| sample.to_sample::<f32>())
                .fold(0.0, |loudest: f32, s| if s.abs() > loudest.abs() { s } else { loudest });
            let _ = producer.push(sample);
        }
    };
    Ok(device.build_input_stream(config, capture, report, None)?)
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, thread::sleep, time::Duration};

    use super::*;

    /// Plays a tone into a real virtual cable and records it from the other end.
    ///
    /// Needs VB-CABLE or BlackHole: `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a virtual audio cable"]
    fn sound_arrives_at_the_virtual_microphone() {
        let mut engine = Engine::new();
        let devices = engine.scan_devices();
        let output = devices.find_virtual_output().expect("no virtual cable installed").clone();
        let input = devices
            .inputs
            .iter()
            .find(|info| cable_family(&info.name) == cable_family(&output.name))
            .expect("the cable has no recording end");

        let device = engine.host.device_by_id(&input.id.parse().unwrap()).unwrap();
        let config = device.default_input_config().unwrap().config();
        let (sender, receiver) = mpsc::channel();
        let channels = usize::from(config.channels);
        let recorder = device
            .build_input_stream(
                config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let _ = sender.send(data.iter().step_by(channels).copied().collect::<Vec<_>>());
                },
                |error| panic!("{error}"),
                None,
            )
            .unwrap();
        recorder.play().unwrap();

        engine.connect_virtual_mic(Some(&output.id), false, None);
        assert!(matches!(engine.virtual_mic_status, Status::Running(_)), "{:?}", engine.virtual_mic_status);

        let tone = |i: usize| (i as f32 / 44_100.0 * 1000.0 * std::f32::consts::TAU).sin() * 0.5;
        let audio = Audio { frames: (0..44_100).map(|i| [tone(i); 2]).collect(), rate: 44_100 };
        assert!(engine.play(1, Arc::new(audio), 1.0, Route::OnlyOthers, false));
        sleep(Duration::from_millis(1500));
        engine.update();
        assert!(engine.playbacks().is_empty(), "the clip should have ended");

        let recorded: Vec<f32> = receiver.try_iter().flatten().collect();
        let start = recorded.iter().position(|s| s.abs() > 0.05).expect("only silence recorded");
        let half_second = config.sample_rate as usize / 2;
        let tone = &recorded[start + 1000..start + 1000 + half_second];
        let crossings = tone.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        let peak = tone.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        println!("{crossings} zero crossings, peak {peak:.3}");
        assert!((990..=1010).contains(&crossings), "expected 1 kHz, got {crossings} Hz");
    }

    #[test]
    #[ignore = "needs a virtual audio cable"]
    fn refuses_to_feed_the_cable_into_itself() {
        let mut engine = Engine::new();
        let devices = engine.scan_devices();
        let output = devices.find_virtual_output().expect("no virtual cable installed");
        let input = devices.inputs.iter().find(|i| cable_family(&i.name).is_some()).unwrap();
        engine.connect_virtual_mic(Some(&output.id), true, Some(&input.id));
        assert!(matches!(engine.mic_status, Status::Failed(_)));
        assert!(matches!(engine.virtual_mic_status, Status::Running(_)));
    }
}
