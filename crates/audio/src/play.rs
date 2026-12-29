// SPDX-License-Identifier: GPL-3.0-or-later
//! Listening to a take. A thread reads the files; the sound callback only copies.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Result, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use podbooth_codecs::{Frame, Mix, Sound, after_cuts, before_cuts};
use podbooth_core::Span;

struct Shared {
    /// Frames of the output that were played.
    played: AtomicU64,
    peak: AtomicU32,
    /// Everything was read.
    read: AtomicBool,
    ended: AtomicBool,
    stop: AtomicBool,
}

/// Both sides, or their middle on a device with one channel.
pub(crate) fn put(sound: Frame, out: &mut [f32]) {
    match out {
        [one] => *one = (sound[0] + sound[1]) / 2.0,
        _ => out.iter_mut().zip(sound).for_each(|(o, s)| *o = s),
    }
}

/// Plays from the moment it is made. Stops when dropped.
pub struct Player {
    _stream: cpal::Stream,
    shared: Arc<Shared>,
    rate: u32,
    /// Seconds without the cuts, and with the music before them.
    from: f64,
    /// Seconds of music before the recording.
    lead: f64,
    pieces: Vec<Span>,
}

impl Player {
    /// Leaves out what was cut. `from` is a moment of the recording; `output` is an id or part of a name; `None` is the system's choice.
    pub fn start(sound: &Sound, from: f64, output: Option<&str>) -> Result<Self> {
        crate::check_responding()?;
        let mut mix = Mix::open(sound)?;
        let from = after_cuts(&sound.pieces, from);
        // From the very beginning, the intro is part of it.
        let (from, lead) = (if from > 0.0 { sound.lead() + from } else { 0.0 }, sound.lead());
        mix.seek((from * f64::from(mix.rate)) as u64)?;
        let device = crate::find(output, false)?;
        let config = device.default_output_config()?;
        ensure!(config.sample_format() == SampleFormat::F32, "the sound output has no format we can use");
        let (rate, channels) = (config.sample_rate(), usize::from(config.channels()));
        let (mut tx, mut rx) = rtrb::RingBuffer::<Frame>::new(rate as usize / 2);
        let shared = Arc::new(Shared {
            played: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            read: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });

        let s = shared.clone();
        std::thread::spawn(move || {
            // Straight lines between samples: enough for listening, and never used for the finished file.
            let step = f64::from(mix.rate) / f64::from(rate);
            let (mut before, mut at) = ([0.0f32; 2], 0.0f64);
            'all: loop {
                let sound = match mix.read(4096) {
                    Ok(sound) if !sound.is_empty() => sound,
                    _ => break,
                };
                while at < sound.len() as f64 {
                    let i = at as usize;
                    let a = if i == 0 { before } else { sound[i - 1] };
                    let part = at.fract() as f32;
                    let value = [0, 1].map(|c| a[c] + (sound[i][c] - a[c]) * part);
                    while tx.push(value).is_err() {
                        if s.stop.load(Relaxed) {
                            break 'all;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    at += step;
                }
                at -= sound.len() as f64;
                before = sound.last().copied().unwrap_or_default();
            }
            s.read.store(true, Relaxed);
        });

        let s = shared.clone();
        let lost = shared.clone();
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: rate, buffer_size: cpal::BufferSize::Default },
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                let done = s.read.load(Relaxed);
                let (mut frames, mut peak) = (0, 0.0f32);
                for frame in out.chunks_exact_mut(channels) {
                    let Ok(value) = rx.pop() else { break };
                    let value = value.map(|s| s.clamp(-1.0, 1.0));
                    put(value, frame);
                    peak = peak.max(value[0].abs()).max(value[1].abs());
                    frames += 1;
                }
                s.played.fetch_add(frames, Relaxed);
                s.peak.fetch_max(peak.to_bits(), Relaxed); // ordered like the floats, as none is negative
                if done && frames == 0 {
                    s.ended.store(true, Relaxed);
                }
            },
            move |e: cpal::Error| {
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
                    lost.ended.store(true, Relaxed);
                }
            },
            None,
        )?;
        stream.play()?;
        Ok(Self { _stream: stream, shared, rate, from, lead, pieces: sound.pieces.clone() })
    }

    /// Seconds from the start of the recording.
    pub fn position(&self) -> f64 {
        let at = self.from + self.shared.played.load(Relaxed) as f64 / f64::from(self.rate);
        before_cuts(&self.pieces, (at - self.lead).max(0.0))
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Relaxed)
    }

    /// The highest sample since the last call.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Relaxed))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

/// One sound of the soundboard, once. Stops when dropped.
pub struct Shot {
    _stream: cpal::Stream,
    played: Arc<AtomicU64>,
    over: Arc<AtomicBool>,
    /// Nanoseconds.
    delay: Arc<AtomicU64>,
    rate: u32,
}

impl Shot {
    pub fn start(path: &std::path::Path, gain: f32, output: Option<&str>) -> Result<Self> {
        crate::check_responding()?;
        let device = crate::find(output, false)?;
        let config = device.default_output_config()?;
        ensure!(config.sample_format() == SampleFormat::F32, "the sound output has no format we can use");
        let (rate, channels) = (config.sample_rate(), usize::from(config.channels()));
        let sound = podbooth_codecs::load(path, rate)?;
        let gain = 10f32.powf(gain / 20.0);
        let (played, over) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let delay = Arc::new(AtomicU64::new(0));
        let late = delay.clone();
        let (count, done, lost) = (played.clone(), over.clone(), over.clone());
        let mut at = 0;
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: rate, buffer_size: cpal::BufferSize::Default },
            move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                let time = info.timestamp();
                late.store(time.playback.saturating_duration_since(time.callback).as_nanos() as u64, Relaxed);
                if at >= sound.len() {
                    done.store(true, Relaxed);
                }
                for (frame, s) in out.chunks_exact_mut(channels).zip(sound.get(at..).unwrap_or_default()) {
                    put(s.map(|s| (s * gain).clamp(-1.0, 1.0)), frame);
                    at += 1;
                }
                count.store(at as u64, Relaxed);
            },
            move |_: cpal::Error| lost.store(true, Relaxed),
            None,
        )?;
        stream.play()?;
        Ok(Self { _stream: stream, played, over, delay, rate })
    }

    /// Seconds from handing a sound to the system until it is heard.
    pub fn delay(&self) -> f64 {
        self.delay.load(Relaxed) as f64 / 1e9
    }

    /// Seconds that were heard. 0 until the device has begun.
    pub fn seconds(&self) -> f64 {
        self.played.load(Relaxed) as f64 / f64::from(self.rate)
    }

    pub fn ended(&self) -> bool {
        self.over.load(Relaxed)
    }
}
