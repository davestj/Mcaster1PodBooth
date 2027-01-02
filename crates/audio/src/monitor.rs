// SPDX-License-Identifier: GPL-3.0-or-later
//! Hearing yourself while you record. The microphone's callback writes into a ring that the
//! headphones' callback reads a moment later. Nothing else is in between, as every
//! millisecond is heard as an echo.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

use anyhow::{Result, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use podbooth_codecs::Frame;

use cpal::{BufferSize, SampleFormat, StreamConfig, SupportedBufferSize};

const RING: usize = 1 << 15;
/// Seconds of delay beyond what the two devices need, for callbacks that come late.
const SPARE: f64 = 0.0015;
/// Louder than this on average for [`HOWL_SECONDS`] is no voice, but speakers feeding the microphone.
const HOWL: f32 = 0.5;
const HOWL_SECONDS: f32 = 0.5;

/// Where the microphones of an input can be heard.
pub(crate) struct Tap {
    /// Left and right, in one so that they stay together.
    ring: Vec<AtomicU64>,
    /// Frames since the input was opened.
    written: AtomicU64,
    /// Of the last callback.
    block: AtomicU32,
    /// Nanoseconds from the microphone to the callback.
    age: AtomicU64,
    /// One bit for each input that is heard, on the left and on the right.
    pub picked: [AtomicU64; 2],
}

impl Tap {
    pub fn new() -> Self {
        Self {
            ring: (0..RING).map(|_| AtomicU64::new(0)).collect(),
            written: AtomicU64::new(0),
            block: AtomicU32::new(0),
            age: AtomicU64::new(0),
            picked: Default::default(),
        }
    }

    /// From the microphone's callback.
    pub fn write(&self, sound: impl ExactSizeIterator<Item = Frame>, age: u64) {
        let (at, count) = (self.written.load(Relaxed), sound.len() as u64);
        for ([l, r], i) in sound.zip(at..) {
            self.ring[i as usize % RING].store(u64::from(l.to_bits()) << 32 | u64::from(r.to_bits()), Relaxed);
        }
        self.block.store(count as u32, Relaxed);
        self.age.store(age, Relaxed);
        self.written.store(at + count, Release);
    }

    fn get(&self, frame: u64) -> Frame {
        let both = self.ring[frame as usize % RING].load(Relaxed);
        [f32::from_bits((both >> 32) as u32), f32::from_bits(both as u32)]
    }
}

/// Follows a [`Tap`] at a steady distance, also when the clocks of the two devices differ.
struct Follower {
    /// Frames of the input for one of the output.
    ratio: f64,
    rate: f64,
    at: Option<f64>,
    /// How far behind it is on average.
    behind: f64,
    /// Grows to 1, so that a new beginning doesn't click.
    ease: f32,
    gaps: u32,
    spare: f64,
    /// What a gap adds to it, as the next one would come for the same reason.
    learns: f64,
    /// What was written when it last began, so that it never repeats itself when nothing new comes.
    begun: u64,
}

impl Follower {
    fn new(from: u32, to: u32, spare: f64) -> Self {
        let rate = f64::from(from);
        Self { ratio: rate / f64::from(to), rate, at: None, behind: 0.0, ease: 0.0, gaps: 0, spare, learns: 0.0, begun: 0 }
    }

    fn fill(&mut self, tap: &Tap, out: &mut [Frame]) {
        out.fill([0.0; 2]);
        let count = tap.written.load(Acquire);
        let (written, block) = (count as f64, f64::from(tap.block.load(Relaxed)));
        let need = out.len() as f64 * self.ratio * 1.01 + 3.0;
        let wanted = need + block / 2.0 + self.spare * self.rate;
        let behind = self.at.map(|at| written - at);
        let fits = |b: f64| b >= need && b < wanted * 2.0 + block + 0.02 * self.rate;
        if !behind.is_some_and(fits) {
            if self.at.is_some() {
                self.gaps += 1;
                self.spare = (self.spare + self.learns).min(MOST.max(self.spare));
            }
            // Begin with some room: whether this moment is just before or after a callback of the
            // microphone isn't known, and the average below finds the right distance.
            let start = wanted + block / 2.0;
            self.at = (block > 0.0 && written > start + 1.0 && count != self.begun).then_some(written - start);
            if self.at.is_some() {
                self.begun = count;
            }
            (self.behind, self.ease) = (start, 0.0);
        }
        let Some(mut at) = self.at else { return };
        self.behind += (written - at - self.behind) * 0.02;
        // At most half a percent, which nobody hears as another pitch.
        let step = self.ratio * (1.0 + ((self.behind - wanted) / self.rate * 0.5).clamp(-0.005, 0.005));
        for s in out {
            let (i, t) = (at as u64, at.fract() as f32);
            let [a, b, c, d] = [i - 1, i, i + 1, i + 2].map(|i| tap.get(i));
            // A curve through four samples.
            let curve = |a: f32, b: f32, c: f32, d: f32| {
                b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
            };
            self.ease = (self.ease + 200.0 / self.rate as f32).min(1.0);
            *s = [0, 1].map(|side| curve(a[side], b[side], c[side], d[side]) * self.ease);
            at += step;
        }
        self.at = Some(at);
    }
}

struct Shared {
    gain: AtomicU32,
    howled: AtomicBool,
    lost: AtomicBool,
    /// Nanoseconds from the microphone to the ear.
    delay: AtomicU64,
    gaps: AtomicU32,
}

/// Microphones on the headphones, until it is dropped.
pub struct Monitor {
    _stream: cpal::Stream,
    shared: Arc<Shared>,
}

impl Monitor {
    /// `input` is the id of the device that writes into `tap`.
    pub(crate) fn start(tap: Arc<Tap>, input: &str, from: u32, gain: f32, output: Option<&str>) -> Result<Self> {
        crate::check_responding()?;
        let device = crate::find(output, false)?;
        let config = device.default_output_config()?;
        ensure!(config.sample_format() == SampleFormat::F32, "the sound output has no format we can use");
        let (rate, channels) = (config.sample_rate(), usize::from(config.channels()));
        // macOS locks up or falls silent when the size of a device's callbacks changes while we
        // use it. If it is also the input, it has the size that was chosen then.
        let same = device.id().is_ok_and(|id| id.to_string() == input);
        let buffer_size = if same { BufferSize::Default } else { quick(config.buffer_size(), rate) };
        let shared = Arc::new(Shared {
            gain: AtomicU32::new(0),
            howled: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            delay: AtomicU64::new(0),
            gaps: AtomicU32::new(0),
        });
        let mut follower = Follower::new(from, rate, SPARE);
        let mut both = [[0.0f32; 2]; 1024];
        let mut loud = 0.0f32;
        let (s, lost) = (shared.clone(), shared.clone());
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: rate, buffer_size },
            move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                if s.howled.load(Relaxed) {
                    return;
                }
                let gain = f32::from_bits(s.gain.load(Relaxed));
                for part in out.chunks_mut(both.len() * channels) {
                    let sound = &mut both[..part.len() / channels];
                    follower.fill(&tap, sound);
                    let mut power = 0.0;
                    for (frame, value) in part.chunks_exact_mut(channels).zip(sound.iter()) {
                        let value = value.map(|s| (s * gain).clamp(-1.0, 1.0));
                        power += (value[0] * value[0]).max(value[1] * value[1]);
                        crate::put(value, frame);
                    }
                    let frames = sound.len().max(1) as f32;
                    loud = if (power / frames).sqrt() > HOWL { loud + frames / rate as f32 } else { 0.0 };
                    if loud > HOWL_SECONDS {
                        s.howled.store(true, Relaxed);
                    }
                }
                let time = info.timestamp();
                let after = time.playback.saturating_duration_since(time.callback).as_nanos() as u64;
                let between = (follower.behind / follower.rate * 1e9) as u64;
                s.delay.store(tap.age.load(Relaxed) + between + after, Relaxed);
                s.gaps.store(follower.gaps, Relaxed);
            },
            move |e: cpal::Error| {
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
                    lost.lost.store(true, Relaxed);
                }
            },
            None,
        )?;
        let monitor = Self { _stream: stream, shared };
        monitor.set_gain(gain);
        monitor._stream.play()?;
        Ok(monitor)
    }

    /// In dB.
    pub fn set_gain(&self, gain: f32) {
        self.shared.gain.store(10f32.powf(gain / 20.0).to_bits(), Relaxed);
    }

    /// It switched itself off, as the speakers fed the microphone.
    pub fn howled(&self) -> bool {
        self.shared.howled.load(Relaxed)
    }

    /// The headphones are gone.
    pub fn lost(&self) -> bool {
        self.shared.lost.load(Relaxed)
    }

    /// Seconds from the microphone to the ear, as far as the devices tell.
    pub fn delay(&self) -> f64 {
        self.shared.delay.load(Relaxed) as f64 / 1e9
    }

    /// How often sound was missing.
    pub fn gaps(&self) -> u32 {
        self.shared.gaps.load(Relaxed)
    }
}

/// For voices that a thread of ours carries, which now and then is a little late.
const CARRIED: f64 = 0.005;
const LEARNS: f64 = 0.003;
const MOST: f64 = 0.03;

/// The microphones as one voice, for a thread that asks at a steady pace.
pub struct Mouth {
    tap: Arc<Tap>,
    follower: Follower,
    both: Vec<Frame>,
}

impl Mouth {
    /// From the rate of the device to that of the listener.
    pub(crate) fn new(tap: Arc<Tap>, from: u32, to: u32) -> Self {
        Self { tap, follower: Follower { learns: LEARNS, ..Follower::new(from, to, CARRIED) }, both: Vec::new() }
    }

    /// Silence while nothing comes from the device.
    pub fn read(&mut self, out: &mut [f32]) {
        self.both.resize(out.len(), [0.0; 2]);
        self.follower.fill(&self.tap, &mut self.both);
        out.iter_mut().zip(&self.both).for_each(|(s, both)| *s = both[0]);
    }
}

/// The voices of others on the headphones, until it is dropped.
pub struct Ear {
    _stream: cpal::Stream,
    tap: Arc<Tap>,
    gain: Arc<AtomicU32>,
    lost: Arc<AtomicBool>,
    gaps: Arc<AtomicU32>,
    speakers: bool,
}

/// Where to put what is heard there.
#[derive(Clone)]
pub struct Whisper(Arc<Tap>);

impl Whisper {
    pub fn say(&self, sound: &[f32]) {
        self.0.write(sound.iter().map(|s| [*s; 2]), 0);
    }
}

impl Ear {
    /// `rate` is that of the sound that comes. `gain` is in dB.
    pub fn open(rate: u32, gain: f32, output: Option<&str>) -> Result<Self> {
        crate::check_responding()?;
        let device = crate::find(output, false)?;
        let config = device.default_output_config()?;
        ensure!(config.sample_format() == SampleFormat::F32, "the sound output has no format we can use");
        let (to, channels) = (config.sample_rate(), usize::from(config.channels()));
        let speakers = device.description().is_ok_and(|d| {
            let name = d.name().to_lowercase();
            d.device_type() == cpal::DeviceType::Speaker || name.contains("speaker")
        });
        let tap = Arc::new(Tap::new());
        let (gain_now, lost, gaps) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let (from, gain_there, lost_there, gaps_there) = (tap.clone(), gain_now.clone(), lost.clone(), gaps.clone());
        let mut follower = Follower { learns: LEARNS, ..Follower::new(rate, to, CARRIED) };
        let mut both = [[0.0f32; 2]; 1024];
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: to, buffer_size: BufferSize::Default },
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                let gain = f32::from_bits(gain_there.load(Relaxed));
                for part in out.chunks_mut(both.len() * channels) {
                    let sound = &mut both[..part.len() / channels];
                    follower.fill(&from, sound);
                    for (frame, value) in part.chunks_exact_mut(channels).zip(sound.iter()) {
                        crate::put(value.map(|s| (s * gain).clamp(-1.0, 1.0)), frame);
                    }
                }
                gaps_there.store(follower.gaps, Relaxed);
            },
            move |e: cpal::Error| {
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
                    lost_there.store(true, Relaxed);
                }
            },
            None,
        )?;
        let ear = Self { _stream: stream, tap, gain: gain_now, lost, gaps, speakers };
        ear.set_gain(gain);
        ear._stream.play()?;
        Ok(ear)
    }

    pub fn whisper(&self) -> Whisper {
        Whisper(self.tap.clone())
    }

    /// In dB.
    pub fn set_gain(&self, gain: f32) {
        self.gain.store(10f32.powf(gain / 20.0).to_bits(), Relaxed);
    }

    /// The headphones are gone.
    pub fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    /// Loudspeakers, as far as the system tells: then the microphone hears the others too.
    pub fn speakers(&self) -> bool {
        self.speakers
    }

    /// How often sound was missing.
    pub fn gaps(&self) -> u32 {
        self.gaps.load(Relaxed)
    }
}

/// About 3 ms, if the device can do it.
pub(crate) fn quick(can: &SupportedBufferSize, rate: u32) -> BufferSize {
    let wanted = (rate / 400).next_power_of_two();
    match can {
        SupportedBufferSize::Range { min, max } if min <= max => BufferSize::Fixed(wanted.clamp(*min, *max)),
        _ => BufferSize::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that stops must not be heard again and again with its last sound.
    #[test]
    fn nothing_is_repeated_when_nothing_comes() {
        let tap = Arc::new(Tap::new());
        let (mut mouth, mut out) = (Mouth::new(tap.clone(), 44_100, 48_000), [0.0; 480]);
        mouth.read(&mut out);
        assert_eq!(out, [0.0; 480]);
        let talk = |tap: &Tap| tap.write((0..441).map(|_| [0.5; 2]), 0);
        let mut heard = false;
        for _ in 0..20 {
            talk(&tap);
            mouth.read(&mut out);
            heard |= out[479] > 0.49;
        }
        assert!(heard);
        (0..10).for_each(|_| mouth.read(&mut out));
        for _ in 0..50 {
            mouth.read(&mut out);
            assert_eq!(out, [0.0; 480]);
        }
        for _ in 0..20 {
            talk(&tap);
            mouth.read(&mut out);
        }
        assert!(out[479] > 0.49);
    }

    /// Two devices whose clocks differ, with callbacks of different size: after the beginning
    /// nothing is missing, the delay stays short, and a tone stays a clean tone.
    #[test]
    fn follows_another_clock_without_gaps() {
        for (from, to, input, output, drift) in [
            (48_000, 48_000, 128, 128, 1.0),
            (48_000, 48_000, 128, 512, 1.0002),
            (44_100, 48_000, 512, 128, 0.9998),
            (96_000, 44_100, 256, 128, 1.0001),
        ] {
            let (tap, mut follower) = (Tap::new(), Follower::new(from, to, SPARE));
            let tone = |i: u64| [(i as f64 * 300.0 / f64::from(from) * std::f64::consts::TAU).sin() as f32 * 0.5, 0.0];
            let (mut written, mut heard, mut most) = (0u64, 0u64, 0.0f64);
            let mut all = Vec::new();
            let mut part = vec![[0.0; 2]; output];
            while heard < u64::from(to) * 20 {
                let now = heard as f64 / f64::from(to) * drift;
                while (written + input) as f64 / f64::from(from) <= now {
                    tap.write((written..written + input).map(tone).collect::<Vec<_>>().into_iter(), 0);
                    written += input;
                }
                follower.fill(&tap, &mut part);
                all.extend(part.iter().map(|[l, r]| {
                    assert_eq!(*r, 0.0);
                    *l
                }));
                heard += output as u64;
                if heard > u64::from(to) * 5 {
                    most = most.max(follower.behind / f64::from(from));
                }
            }
            let name = format!("{from} to {to}, {input} and {output}");
            assert_eq!(follower.gaps, 0, "{name}");
            let blocks = input as f64 / f64::from(from) + output as f64 / f64::from(to);
            assert!(most < blocks + 0.004, "{name}: {most}");
            // For a sine, what follows is fixed by the two samples before it.
            let turn = 2.0 * (300.0 / f64::from(to) * std::f64::consts::TAU).cos() as f32;
            let error = all[to as usize * 5..].windows(3).fold(0.0f32, |m, w| m.max((w[0] + w[2] - turn * w[1]).abs()));
            assert!(error < 0.001, "{name}: {error}");
        }
    }
}
