// SPDX-License-Identifier: GPL-3.0-or-later
// From Mcaster1MovieMate, commit 9b7f3ff, without changing the rate of devices.
//! Recording. An [`Input`] keeps a device open and metered; takes start and stop on it at once.
//!
//! The audio callback only copies into a lock-free ring. One worker thread owns the device,
//! writes the disk and does anything that can block, so neither sound nor window ever waits.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, I24, SampleFormat, SizedSample, StreamConfig};

use podbooth_codecs::TakeWriter;

use crate::Meter;
use crate::clock_nanos;
use crate::monitor::{Monitor, Mouth, Tap, quick};

/// A device that sends nothing for this long is taken to be gone.
const STALLED: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputSettings {
    /// Id, or part of a name. `None` is the system's choice.
    pub device: Option<String>,
    /// Which of the device's inputs to record, counted from 0; empty for all.
    pub channels: Vec<usize>,
    /// Small callbacks, for [`Input::monitor`]. Nothing of ours may play on the device while it opens.
    pub quick: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputFormat {
    pub device: String,
    /// The device's stable id.
    pub id: String,
    pub format: String,
    pub rate: u32,
    /// Channels in a take, unless its parts say otherwise.
    pub channels: u16,
    /// How many inputs the device has.
    pub inputs: u16,
}

#[derive(Debug, Clone)]
pub struct Take {
    pub path: PathBuf,
    pub input: InputFormat,
    pub frames: u64,
    /// When the first sample was captured, on the clock shared with playback.
    pub started: i64,
    /// The same for its end. The device's own clock is not exactly as fast as ours.
    pub ended: i64,
    /// Frames replaced by silence because the disk writer fell behind.
    pub lost_frames: u64,
    /// Glitches the driver itself reported.
    pub xruns: u32,
    pub callback_frames: u32,
    pub peak_dbfs: Vec<f64>,
    /// Every sample was exactly zero. On macOS this usually means microphone access is denied.
    pub digital_silence: bool,
    pub device_lost: bool,
}

impl Take {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.input.rate as f64
    }

    /// When it began and ended.
    pub fn moments(&self) -> Option<(Instant, Instant)> {
        Some((crate::instant(self.started)?, crate::instant(self.ended)?))
    }
}

/// One file of a take.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    pub path: PathBuf,
    /// Which of the device's inputs go into it, counted from 0; empty for those the input was opened with.
    pub channels: Vec<usize>,
}

#[derive(Debug)]
pub enum Event {
    Ready(InputFormat),
    /// One for each part, all of the same moment.
    Finished(Vec<Take>),
    /// The input is closed. Any take was finished first.
    Failed(String),
}

enum Command {
    Start(Vec<Part>, Option<u64>),
    Stop,
}

struct Shared {
    lost_frames: AtomicU64,
    xruns: AtomicU32,
    callback_frames: AtomicU32,
    lost: AtomicBool,
    /// When frame 0 of the stream was captured.
    origin: AtomicI64,
    /// When the first sample of the take was captured. `MAX` until there is one.
    begun: AtomicI64,
    /// VU and peak of the first two recorded channels.
    levels: [[AtomicU32; 2]; 2],
    /// Highest sample of each of the device's inputs since it was last asked for.
    peaks: [AtomicU32; 64],
    recorded: AtomicU64,
    recording: AtomicBool,
    tap: Arc<Tap>,
    /// For the others in the show.
    mouth: Arc<Tap>,
}

pub struct Input {
    commands: Option<Sender<Command>>,
    events: Receiver<Event>,
    shared: Arc<Shared>,
}

impl Input {
    /// Lets inputs be heard on the left and on the right, one bit for each.
    pub fn hear(&self, picked: [u64; 2]) {
        self.shared.tap.picked.iter().zip(picked).for_each(|(to, p)| to.store(p, Relaxed));
    }

    /// Plays what [`Input::hear`] picked, until it is dropped. `gain` is in dB. Nothing else of ours
    /// may play on that output while this begins.
    pub fn monitor(&self, format: &InputFormat, gain: f32, output: Option<&str>) -> Result<Monitor> {
        Monitor::start(self.shared.tap.clone(), &format.id, format.rate, gain, output)
    }

    /// Which inputs are in the voice, one bit for each.
    pub fn speak(&self, picked: u64) {
        self.shared.mouth.picked[0].store(picked, Relaxed);
    }

    /// What [`Input::speak`] picked, at another rate.
    pub fn mouth(&self, format: &InputFormat, rate: u32) -> Mouth {
        Mouth::new(self.shared.mouth.clone(), format.rate, rate)
    }

    /// Returns at once; [`Event::Ready`] or [`Event::Failed`] follows.
    pub fn open(settings: InputSettings) -> Self {
        let (commands, orders) = channel();
        let (tell, events) = channel();
        let shared = Arc::new(Shared {
            lost_frames: AtomicU64::new(0),
            xruns: AtomicU32::new(0),
            callback_frames: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            origin: AtomicI64::new(i64::MAX),
            begun: AtomicI64::new(i64::MAX),
            levels: Default::default(),
            peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            recorded: AtomicU64::new(0),
            recording: AtomicBool::new(false),
            tap: Arc::new(Tap::new()),
            mouth: Arc::new(Tap::new()),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = work(&settings, &orders, &tell, &s) {
                let _ = tell.send(Event::Failed(format!("{e:#}")));
            }
            s.recording.store(false, Relaxed);
        });
        Self { commands: Some(commands), events, shared }
    }

    /// Begin a take, ending by itself after `frames` if given.
    pub fn start(&self, parts: Vec<Part>, frames: Option<u64>) {
        self.shared.recorded.store(0, Relaxed);
        self.shared.begun.store(i64::MAX, Relaxed);
        self.shared.recording.store(true, Relaxed);
        self.send(Command::Start(parts, frames));
    }

    /// [`Event::Finished`] follows once the file is complete.
    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    fn send(&self, c: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(c);
        }
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn wait(&self, time: Duration) -> Result<Event> {
        self.events.recv_timeout(time).context("the sound device did not answer")
    }

    /// When the first sample of the take that runs was captured.
    pub fn started(&self) -> Option<Instant> {
        let begun = self.shared.begun.load(Relaxed);
        if begun == i64::MAX { None } else { crate::instant(begun) }
    }

    pub fn recorded_frames(&self) -> u64 {
        self.shared.recorded.load(Relaxed)
    }

    /// The highest sample of one of the device's inputs since the last call.
    pub fn peak(&self, channel: usize) -> f32 {
        self.shared.peaks.get(channel).map_or(0.0, |p| f32::from_bits(p.swap(0, Relaxed)))
    }

    /// Per channel: the VU level now and the highest sample since the last call.
    pub fn levels(&self) -> [(f32, f32); 2] {
        std::array::from_fn(|i| {
            let [vu, peak] = &self.shared.levels[i];
            (f32::from_bits(vu.load(Relaxed)), f32::from_bits(peak.swap(0, Relaxed)))
        })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // The worker ends when it can't be told anything more. Give it time to complete a file,
        // but don't wait on a device that hangs while closing.
        self.commands = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.shared.recording.load(Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

struct Writing {
    files: Vec<File>,
    left: Option<u64>,
    started: i64,
    /// Frames that came from the device before.
    before: u64,
    lost_before: u64,
    xruns_before: u32,
}

struct File {
    writer: TakeWriter,
    path: PathBuf,
    channels: Vec<usize>,
    peaks: Vec<u32>,
}

impl Writing {
    fn finish(self, input: &InputFormat, shared: &Shared) -> Result<Vec<Take>> {
        let (started, lost_before, xruns_before) = (self.started, self.lost_before, self.xruns_before);
        let (before, origin) = (self.before, shared.origin.load(Relaxed));
        let one = |f: File| {
            let frames = f.writer.finish().with_context(|| format!("finishing {}", f.path.display()))?;
            Ok(Take {
                path: f.path,
                input: InputFormat { channels: f.channels.len() as u16, ..input.clone() },
                frames,
                started,
                ended: origin + ((before + frames) as f64 / input.rate as f64 * 1e9) as i64,
                lost_frames: shared.lost_frames.load(Relaxed) - lost_before,
                xruns: shared.xruns.load(Relaxed) - xruns_before,
                callback_frames: shared.callback_frames.load(Relaxed),
                digital_silence: f.peaks.iter().all(|p| *p == 0),
                peak_dbfs: f.peaks.iter().map(|p| 20.0 * (*p as f64 / 8_388_608.0).log10()).collect(),
                device_lost: shared.lost.load(Relaxed),
            })
        };
        self.files.into_iter().map(one).collect()
    }

    /// `sound` has whole frames of `all` channels.
    fn write(&mut self, sound: &[i32], all: usize) -> Result<()> {
        let mut own = Vec::new();
        for f in &mut self.files {
            own.clear();
            for frame in sound.chunks_exact(all) {
                for (c, peak) in f.channels.iter().zip(&mut f.peaks) {
                    own.push(frame[*c]);
                    *peak = (*peak).max(frame[*c].unsigned_abs());
                }
            }
            f.writer.write(&own).with_context(|| format!("can't write {}", f.path.display()))?;
        }
        Ok(())
    }
}

fn work(settings: &InputSettings, orders: &Receiver<Command>, tell: &Sender<Event>, shared: &Arc<Shared>) -> Result<()> {
    // One at a time: the last input may still be closing the same device.
    static OPEN: Mutex<()> = Mutex::new(());
    let begun = Instant::now();
    let _open = loop {
        match OPEN.try_lock() {
            Ok(open) => break open,
            Err(TryLockError::Poisoned(open)) => break open.into_inner(),
            Err(TryLockError::WouldBlock) => ensure!(begun.elapsed() < STALLED * 4, "the last sound device doesn't close"),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    crate::check_responding()?;
    let device = crate::find(settings.device.as_deref(), true)?;
    let ranges: Vec<_> = device.supported_input_configs()?.collect();
    // The rate the device is at. Changing it would change it for every program.
    let rate = device.default_input_config()?.sample_rate();
    let at_rate = |r: &&cpal::SupportedStreamConfigRange| (r.min_sample_rate()..=r.max_sample_rate()).contains(&rate);
    let all = crate::channels_of(ranges.iter().filter(at_rate).map(|r| r.channels()), crate::normal_channels(&device)) as usize;
    ensure!(all > 0, "the device can't record at {rate} Hz");
    // 32-bit float holds a 24-bit sample exactly, so F32 loses nothing where I24 isn't offered.
    let format = [SampleFormat::I24, SampleFormat::I32, SampleFormat::F32]
        .into_iter()
        .find(|f| ranges.iter().any(|r| at_rate(&r) && r.sample_format() == *f && r.channels() as usize == all))
        .ok_or_else(|| anyhow!("device offers no 24-bit capable format"))?;
    let picked: Vec<usize> = match settings.channels.as_slice() {
        [] => (0..all).collect(),
        c => c.iter().copied().filter(|c| *c < all).collect(),
    };
    ensure!(!picked.is_empty(), "the device has only {all} inputs");

    let buffer_size = match ranges.iter().find(at_rate) {
        Some(r) if settings.quick => quick(r.buffer_size(), rate),
        _ => BufferSize::Default,
    };
    let config = StreamConfig { channels: all as u16, sample_rate: rate, buffer_size };
    let (tx, mut rx) = rtrb::RingBuffer::new(rate as usize * all * 4); // 4 seconds
    let stream = match format {
        SampleFormat::I24 => open::<I24>(&device, config, tx, shared, |s| s.inner())?,
        SampleFormat::I32 => open::<i32>(&device, config, tx, shared, |s| s >> 8)?,
        _ => open::<f32>(&device, config, tx, shared, |s| {
            (s as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32
        })?,
    };
    stream.play()?;
    let input = InputFormat {
        device: device.description()?.name().to_owned(),
        id: device.id()?.to_string(),
        format: format.to_string(),
        rate,
        channels: picked.len() as u16,
        inputs: all as u16,
    };

    let mut ready = false;
    let mut read = 0u64;
    let mut heard = Instant::now();
    let mut meters = [Meter::new(rate), Meter::new(rate)];
    let mut take: Option<Writing> = None;
    let mut kept: Vec<i32> = Vec::new();
    let mut closing = false;
    loop {
        // Everything captured before a Stop still belongs to the take, so read first, then obey.
        let n = rx.slots();
        let n = n - n % all;
        if n > 0 {
            heard = Instant::now();
            if !ready {
                ready = true;
                let _ = tell.send(Event::Ready(input.clone()));
            }
            let chunk = rx.read_chunk(n)?;
            let (a, b) = chunk.as_slices();
            kept.clear();
            kept.extend_from_slice(a);
            kept.extend_from_slice(b);
            chunk.commit_all();
            let frames = (n / all) as u64;
            for f in kept.chunks_exact(all) {
                meters[0].feed(f[picked[0]] as f32 / 8_388_608.0);
                meters[1].feed(f[picked[1.min(picked.len() - 1)]] as f32 / 8_388_608.0);
            }
            for (c, out) in shared.peaks.iter().enumerate().take(all) {
                let most = kept.iter().skip(c).step_by(all).map(|s| s.unsigned_abs()).max().unwrap_or(0);
                out.fetch_max((most as f32 / 8_388_608.0).to_bits(), Relaxed); // ordered like the floats
            }
            for (m, out) in meters.iter_mut().zip(&shared.levels) {
                out[0].store(m.vu().to_bits(), Relaxed);
                out[1].fetch_max(m.take_peak().to_bits(), Relaxed);
            }
            if let Some(t) = &mut take {
                let use_frames = t.left.map_or(frames, |l| l.min(frames));
                let written = t.write(&kept[..use_frames as usize * all], all);
                if let Some(l) = &mut t.left {
                    *l -= use_frames;
                }
                if let Err(e) = written {
                    // Most likely a full disk. What was written before is a valid file.
                    if let Some(Ok(done)) = take.take().map(|t| t.finish(&input, shared)) {
                        let _ = tell.send(Event::Finished(done));
                    }
                    bail!("recording stopped, {e:#}");
                }
                shared.recorded.fetch_add(use_frames, Relaxed);
            }
            read += frames;
        }
        if heard.elapsed() > if ready { STALLED } else { STALLED * 4 } {
            shared.lost.store(true, Relaxed);
        }
        let lost = shared.lost.load(Relaxed);
        let full = take.as_ref().is_some_and(|t| t.left == Some(0));
        let order = match orders.try_recv() {
            Ok(o) => Some(o),
            Err(TryRecvError::Disconnected) => {
                closing = true;
                None
            }
            Err(TryRecvError::Empty) => None,
        };
        if (lost || full || closing || matches!(order, Some(Command::Stop)))
            && let Some(t) = take.take()
        {
            let done = t.finish(&input, shared)?;
            shared.recording.store(false, Relaxed);
            let _ = tell.send(Event::Finished(done));
        }
        ensure!(!lost, "\"{}\" was disconnected or stopped responding", input.device);
        if closing {
            return Ok(());
        }
        if let Some(Command::Start(parts, left)) = order {
            let mut files = Vec::new();
            for Part { path, channels } in parts {
                let channels = if channels.is_empty() { picked.clone() } else { channels };
                if let Some(c) = channels.iter().find(|c| **c >= all) {
                    bail!("\"{}\" has no input {}", input.device, c + 1);
                }
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                }
                let writer = TakeWriter::create(&path, channels.len() as u16, rate)
                    .with_context(|| format!("creating {}", path.display()))?;
                files.push(File { writer, path, peaks: vec![0; channels.len()], channels });
            }
            let started = shared.origin.load(Relaxed) + (read as f64 / rate as f64 * 1e9) as i64;
            shared.begun.store(started, Relaxed);
            take = Some(Writing {
                files,
                left,
                started,
                before: read,
                lost_before: shared.lost_frames.load(Relaxed),
                xruns_before: shared.xruns.load(Relaxed),
            });
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn open<T: SizedSample + Send + 'static>(
    device: &cpal::Device,
    config: StreamConfig,
    mut tx: rtrb::Producer<i32>,
    shared: &Arc<Shared>,
    to_i24: fn(T) -> i32,
) -> Result<cpal::Stream> {
    let (data, errors) = (shared.clone(), shared.clone());
    let channels = config.channels as usize;
    let rate = config.sample_rate as f64;
    let mut frames = 0u64;
    let mut owed = 0usize;
    Ok(device.build_input_stream(
        config,
        move |input: &[T], info: &cpal::InputCallbackInfo| {
            let t = info.timestamp();
            let age = t.callback.duration_since(t.capture).as_nanos() as i64;
            let origin = clock_nanos() - age - (frames as f64 / rate * 1e9) as i64;
            // A callback can run late but never early, so trust the earliest, and follow the
            // device's own clock slowly.
            let old = data.origin.load(Relaxed);
            data.origin.store(if origin < old { origin } else { old + (origin - old) / 200 }, Relaxed);
            frames += (input.len() / channels) as u64;
            data.callback_frames.store((input.len() / channels) as u32, Relaxed);

            for tap in [&data.tap, &data.mouth] {
                let picked = [0, 1].map(|side: usize| tap.picked[side].load(Relaxed));
                let one = |f: &[T]| {
                    picked.map(|picked| {
                        let heard = f.iter().take(64).enumerate().filter(|(c, _)| picked >> c & 1 == 1);
                        heard.map(|(_, s)| to_i24(*s) as f32 / 8_388_608.0).sum()
                    })
                };
                tap.write(input.chunks_exact(channels).map(one), age.max(0) as u64);
            }

            // Sound that didn't fit earlier is made up with silence, so that what follows stays
            // in time. Only whole frames, so channels never swap.
            let fill = owed.min(tx.slots());
            let fill = fill - fill % channels;
            if fill > 0
                && let Ok(chunk) = tx.write_chunk_uninit(fill)
            {
                chunk.fill_from_iter(std::iter::repeat_n(0, fill));
                owed -= fill;
            }
            let n = if owed > 0 { 0 } else { input.len().min(tx.slots()) };
            let n = n - n % channels;
            if let Ok(chunk) = tx.write_chunk_uninit(n) {
                chunk.fill_from_iter(input[..n].iter().map(|s| to_i24(*s)));
            }
            owed += input.len() - n;
            data.lost_frames.fetch_add(((input.len() - n) / channels) as u64, Relaxed);
        },
        move |e: cpal::Error| match e.kind() {
            ErrorKind::Xrun => {
                errors.xruns.fetch_add(1, Relaxed);
            }
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                errors.lost.store(true, Relaxed);
            }
            _ => eprintln!("audio device: {e}"),
        },
        None,
    )?)
}

/// Record a set time from a device, start to finish.
pub fn record(settings: InputSettings, duration: Duration, path: &Path) -> Result<Take> {
    let input = Input::open(settings);
    let rate = match input.wait(Duration::from_secs(25))? {
        Event::Ready(f) => f.rate,
        Event::Failed(e) => bail!(e),
        Event::Finished(_) => bail!("nothing was recorded"),
    };
    input.start(vec![Part { path: path.to_owned(), channels: Vec::new() }], Some((duration.as_secs_f64() * rate as f64) as u64));
    match input.wait(duration + Duration::from_secs(10))? {
        Event::Finished(mut t) => t.pop().context("nothing was recorded"),
        Event::Failed(e) => bail!(e),
        Event::Ready(_) => bail!("the device restarted"),
    }
}
