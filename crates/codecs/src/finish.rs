// SPDX-License-Identifier: GPL-3.0-or-later
//! From recordings to an episode: mixed, at the right loudness, without clipping, as MP3.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use ebur128::{EbuR128, Mode};
use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig};

use crate::{Frame, Mix, Sound, Tags, TakeWriter};

/// LUFS, in stereo.
pub const LOUDNESS: f64 = -16.0;
/// The highest true peak, in dBTP.
pub const PEAK: f64 = -1.0;
/// Kept below [`PEAK`], as encoding to MP3 and the curve between samples add a little.
const CEILING: f32 = 0.79;
const BLOCK: usize = 1 << 14;
/// Joint stereo: a voice in the middle gets nearly all of it.
const BITRATE: u32 = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub path: PathBuf,
    pub seconds: f64,
    pub bytes: u64,
    /// Before encoding, in LUFS and dBTP.
    pub loudness: f64,
    pub peak: f64,
}

/// What makes the take as loud as it should be, and how loud and high it becomes.
fn level(sound: &Sound, progress: &mut dyn FnMut(f32) -> bool) -> Result<(f32, f64, f64)> {
    let raw = measure(sound, 1.0, &mut |p| progress(p / 3.0))?;
    ensure!(raw.0.is_finite() && raw.0 > -65.0, "there is nothing to hear in this take");
    let mut gain = 10f64.powf((LOUDNESS - raw.0) / 20.0);
    // The limiter takes some loudness away, so look at the result once and make up for it.
    let first = measure(sound, gain as f32, &mut |p| progress((1.0 + p) / 3.0))?;
    gain *= 10f64.powf((LOUDNESS - first.0).clamp(-3.0, 3.0) / 20.0);
    let (loudness, peak) = measure(sound, gain as f32, &mut |p| progress((2.0 + p) / 3.0))?;
    Ok((gain as f32, loudness, peak))
}

/// Makes the MP3. `progress` goes from 0 to 1 and stops the work by returning false. The file
/// appears under its name only when it is complete.
pub fn finish(sound: &Sound, tags: &Tags, out: &Path, mut progress: impl FnMut(f32) -> bool) -> Result<Finished> {
    let (gain, loudness, peak) = level(sound, &mut |p| progress(p * 0.75))?;
    let new = out.with_extension("mp3.new");
    let result = encode(sound, &tags.bytes(), gain, &new, &mut |p| progress(0.75 + p * 0.25)).and_then(|(seconds, bytes)| {
        std::fs::rename(&new, out).with_context(|| format!("saving {}", out.display()))?;
        Ok(Finished { path: out.to_owned(), seconds, bytes, loudness, peak })
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// The same sound as in the MP3, as a WAV file for a video, and its sample rate. A file of that name is replaced.
pub fn master(sound: &Sound, out: &Path, mut progress: impl FnMut(f32) -> bool) -> Result<(Finished, u32)> {
    let (gain, loudness, peak) = level(sound, &mut |p| progress(p * 0.85))?;
    let mut write = || -> Result<(Finished, u32)> {
        let mut chain = Chain::open(sound, gain)?;
        let rate = chain.rate;
        if out.exists() {
            std::fs::remove_file(out)?;
        }
        let mut writer = TakeWriter::create(out, 2, rate).with_context(|| format!("creating {}", out.display()))?;
        while let Some(sound) = chain.next()? {
            let whole = |s: &f32| (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
            writer.write(&sound.as_flattened().iter().map(whole).collect::<Vec<_>>())?;
            ensure!(progress(0.85 + chain.part() * 0.15), "canceled");
        }
        let seconds = writer.finish()? as f64 / f64::from(rate);
        let bytes = std::fs::metadata(out)?.len();
        Ok((Finished { path: out.to_owned(), seconds, bytes, loudness, peak }, rate))
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

/// The finished sound in blocks: mixed, at 44.1 or 48 kHz, with gain and limiter.
struct Chain {
    mix: Mix,
    thin: Thin,
    limiter: Limiter,
    gain: f32,
    rate: u32,
    read: u64,
    done: bool,
}

impl Chain {
    fn open(sound: &Sound, gain: f32) -> Result<Self> {
        let mix = Mix::open(sound)?;
        // Interfaces often run at 96 or 192 kHz. MP3 ends at 48.
        let step = match mix.rate {
            32_000 | 44_100 | 48_000 => 1,
            88_200 | 96_000 => 2,
            176_400 | 192_000 => 4,
            other => return Err(anyhow!("recordings at {other} Hz can't become an MP3 yet")),
        };
        let rate = mix.rate / step as u32;
        Ok(Self { mix, thin: Thin::new(step), limiter: Limiter::new(rate), gain, rate, read: 0, done: false })
    }

    fn next(&mut self) -> Result<Option<Vec<Frame>>> {
        if self.done {
            return Ok(None);
        }
        let mut sound = self.mix.read(BLOCK)?;
        self.read += sound.len() as u64;
        if sound.is_empty() {
            self.done = true;
            let mut rest = self.thin.feed(&vec![[0.0; 2]; self.thin.delay()]);
            rest.extend(vec![[0.0; 2]; self.limiter.delay()]);
            return Ok(Some(self.limiter.feed(&rest)));
        }
        sound.as_flattened_mut().iter_mut().for_each(|s| *s *= self.gain);
        let thin = self.thin.feed(&sound);
        Ok(Some(self.limiter.feed(&thin)))
    }

    fn part(&self) -> f32 {
        self.read as f32 / self.mix.frames.max(1) as f32
    }
}

fn measure(sound: &Sound, gain: f32, progress: &mut dyn FnMut(f32) -> bool) -> Result<(f64, f64)> {
    let mut chain = Chain::open(sound, gain)?;
    let mut meter = EbuR128::new(2, chain.rate, Mode::I | Mode::TRUE_PEAK)?;
    while let Some(sound) = chain.next()? {
        meter.add_frames_f32(sound.as_flattened())?;
        ensure!(progress(chain.part()), "canceled");
    }
    Ok((meter.loudness_global()?, 20.0 * meter.true_peak(0)?.max(meter.true_peak(1)?).max(1e-9).log10()))
}

fn encode(sound: &Sound, tags: &[u8], gain: f32, out: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(f64, u64)> {
    let mut chain = Chain::open(sound, gain)?;
    let mut encoder = Mp3Encoder::new(Mp3EncoderConfig { bitrate_kbps: BITRATE, vbr_quality: None });
    let mut file = BufWriter::new(File::create(out).with_context(|| format!("creating {}", out.display()))?);
    file.write_all(tags)?;
    let mut samples = 0u64;
    while let Some(sound) = chain.next()? {
        samples += sound.len() as u64;
        encoder.push_pcm_f32(sound.as_flattened(), 2, chain.rate).map_err(|e| anyhow!("encoding: {e}"))?;
        while let Ok(packet) = encoder.next_packet() {
            file.write_all(&packet)?;
        }
        ensure!(progress(chain.part()), "canceled");
    }
    encoder.finish();
    while let Ok(packet) = encoder.next_packet() {
        file.write_all(&packet)?;
    }
    // The first frame of the sound tells players the exact length, which is only known now.
    if let Some(tag) = encoder.lame_tag_frame() {
        file.seek(SeekFrom::Start(tags.len() as u64))?;
        file.write_all(tag)?;
    }
    file.flush()?;
    file.get_ref().sync_all()?;
    Ok((samples as f64 / f64::from(chain.rate), file.get_ref().metadata()?.len()))
}

/// Keeps one of every `step` samples, after removing what would fold back into hearing.
struct Thin {
    step: usize,
    filter: Vec<f32>,
    past: VecDeque<Frame>,
    count: usize,
    skip: usize,
}

impl Thin {
    fn new(step: usize) -> Self {
        let half = 48 * step;
        // Lets through up to 0.454 of the new rate, 21.8 kHz of 48.
        let cut = 0.454 / step as f64;
        let tap = |i: usize| {
            let x = i as f64 - half as f64;
            let sinc = if x == 0.0 { 2.0 * cut } else { (std::f64::consts::TAU * cut * x).sin() / (std::f64::consts::PI * x) };
            let turn = std::f64::consts::PI * i as f64 / half as f64;
            sinc * (0.42 - 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos())
        };
        let filter: Vec<f64> = if step == 1 { vec![1.0] } else { (0..=2 * half).map(tap).collect() };
        let sum: f64 = filter.iter().sum();
        let skip = filter.len() / 2;
        Self {
            step,
            past: vec![[0.0; 2]; filter.len()].into(),
            filter: filter.iter().map(|f| (f / sum) as f32).collect(),
            count: 0,
            skip,
        }
    }

    fn delay(&self) -> usize {
        self.filter.len() / 2
    }

    fn feed(&mut self, sound: &[Frame]) -> Vec<Frame> {
        if self.step == 1 {
            return sound.to_vec();
        }
        let mut out = Vec::with_capacity(sound.len() / self.step + 1);
        for s in sound {
            self.past.pop_front();
            self.past.push_back(*s);
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            if self.count == 0 {
                let add = |[l, r]: Frame, ([a, b], f): (&Frame, &f32)| [l + a * f, r + b * f];
                out.push(self.past.iter().zip(&self.filter).fold([0.0; 2], add));
            }
            self.count = (self.count + 1) % self.step;
        }
        out
    }
}

/// Turns loud moments down before they arrive, on both sides alike so that nothing moves. No sample ends up above [`CEILING`].
struct Limiter {
    ahead: usize,
    release: f32,
    past: VecDeque<Frame>,
    /// Smallest gain needed in the window, as (sample number, gain), rising.
    needed: VecDeque<(u64, f32)>,
    held: f32,
    smooth: VecDeque<f32>,
    sum: f64,
    at: u64,
    skip: usize,
}

impl Limiter {
    fn new(rate: u32) -> Self {
        let ahead = (rate / 200) as usize; // 5 ms
        Self {
            ahead,
            release: 1.0 - (-1.0 / (0.12 * rate as f32)).exp(),
            past: vec![[0.0; 2]; ahead].into(),
            needed: VecDeque::new(),
            held: 1.0,
            smooth: vec![1.0; ahead].into(),
            sum: ahead as f64,
            at: 0,
            skip: ahead,
        }
    }

    fn delay(&self) -> usize {
        self.ahead
    }

    fn feed(&mut self, sound: &[Frame]) -> Vec<Frame> {
        let mut out = Vec::with_capacity(sound.len());
        for s in sound {
            let need = (CEILING / s[0].abs().max(s[1].abs()).max(1e-9)).min(1.0);
            while self.needed.back().is_some_and(|(_, g)| *g >= need) {
                self.needed.pop_back();
            }
            self.needed.push_back((self.at, need));
            while self.needed.front().is_some_and(|(n, _)| n + (self.ahead as u64) < self.at) {
                self.needed.pop_front();
            }
            let least = self.needed.front().map_or(1.0, |(_, g)| *g);
            self.held = least.min(self.held + (1.0 - self.held) * self.release);
            // The average of held values reaches the lowest one just as its sample leaves.
            self.sum += f64::from(self.held) - f64::from(self.smooth.pop_front().unwrap_or(1.0));
            self.smooth.push_back(self.held);
            self.past.push_back(*s);
            let late = self.past.pop_front().unwrap_or_default();
            self.at += 1;
            if self.skip > 0 {
                self.skip -= 1;
            } else {
                let gain = (self.sum / self.ahead as f64) as f32;
                out.push(late.map(|s| s * gain));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Chapter;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("podbooth-codecs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Something like talking: bursts of a buzz with sharp peaks, at a given level.
    fn talk(path: &Path, rate: u32, seconds: u32, level: f32, pitch: f32) {
        let mut writer = TakeWriter::create(path, 1, rate).unwrap();
        let sound: Vec<i32> = (0..rate * seconds)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let burst = (t * 3.1).sin().max(0.0);
                let buzz: f32 = (1..12).map(|k| (t * pitch * k as f32 * std::f32::consts::TAU).sin() / k as f32).sum();
                (buzz * burst * level * 8_388_607.0).clamp(-8_388_608.0, 8_388_607.0) as i32
            })
            .collect();
        writer.write(&sound).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn quiet_recordings_reach_the_loudness_without_clipping() {
        let try_rate = |rate: u32| {
            let folder = folder(&format!("loud-{rate}"));
            let files = [folder.join("a.wav"), folder.join("b.wav")];
            talk(&files[0], rate, 8, 0.02, 110.0);
            talk(&files[1], rate, 6, 0.01, 190.0);
            let done = finish(&Sound::plain(&files), &Tags::default(), &folder.join("out.mp3"), |_| true).unwrap();
            assert!((done.loudness - LOUDNESS).abs() < 0.5, "{rate}: {}", done.loudness);
            assert!(done.peak <= PEAK, "{rate}: {}", done.peak);
            assert!((done.seconds - 8.0).abs() < 0.001, "{rate}: {}", done.seconds);
            std::fs::remove_dir_all(folder).unwrap();
        };
        std::thread::scope(|s| {
            for rate in [44_100, 48_000, 96_000, 192_000] {
                s.spawn(move || try_rate(rate));
            }
        });
    }

    #[test]
    fn silence_and_canceling_leave_no_file() {
        let folder = folder("none");
        let files = [folder.join("a.wav")];
        talk(&files[0], 48_000, 2, 0.0, 110.0);
        assert!(finish(&Sound::plain(&files), &Tags::default(), &folder.join("out.mp3"), |_| true).is_err());
        std::fs::remove_file(&files[0]).unwrap();
        talk(&files[0], 48_000, 2, 0.1, 110.0);
        assert!(finish(&Sound::plain(&files), &Tags::default(), &folder.join("out.mp3"), |p| p < 0.9).is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// ffprobe is not part of the app, so without it this test says nothing.
    #[test]
    fn players_read_the_tags() {
        let folder = folder("tags");
        let files = [folder.join("a.wav")];
        talk(&files[0], 48_000, 4, 0.1, 110.0);
        let chapter = |from, to, name: &str| Chapter { from, to, name: name.into() };
        let tags = Tags {
            title: "Pilot \u{2013} Größe".into(),
            author: "Dave".into(),
            show: "Friday Night Talk".into(),
            number: 7,
            year: 2026,
            notes: "Two lines\nof notes".into(),
            cover: Vec::new(),
            chapters: vec![chapter(0.0, 1.5, "Hello"), chapter(1.5, 4.0, "News & more")],
        };
        let out = folder.join("out.mp3");
        let done = finish(&Sound::plain(&files), &tags, &out, |_| true).unwrap();
        assert_eq!(done.bytes, std::fs::metadata(&out).unwrap().len());
        let args = ["-v", "error", "-show_streams", "-show_chapters", "-show_format", "-of", "default=nw=1"];
        if let Ok(probe) = std::process::Command::new("ffprobe").args(args).arg(&out).output() {
            assert!(probe.stderr.is_empty(), "{}", String::from_utf8_lossy(&probe.stderr));
            let text = String::from_utf8(probe.stdout).unwrap();
            for line in [
                "TAG:title=Pilot \u{2013} Größe",
                "TAG:title=News & more",
                "end_time=1.500000",
                // Older ones count the padding too, and say 4.032.
                "duration=4.0",
                "TAG:track=7",
                "channels=2",
            ] {
                assert!(text.contains(line), "{line} is not in {text}");
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn thinning_keeps_what_is_heard_and_removes_what_would_fold() {
        let level = |hz: f64| {
            let sound: Vec<Frame> =
                (0..96_000).map(|i| [(f64::from(i) * hz / 96_000.0 * std::f64::consts::TAU).sin() as f32; 2]).collect();
            let out = Thin::new(2).feed(&sound);
            out[1000..40_000].iter().fold(0.0f32, |m, s| m.max(s[0].abs()))
        };
        assert!((level(1000.0) - 1.0).abs() < 0.01);
        assert!((level(18_000.0) - 1.0).abs() < 0.02);
        assert!(level(30_000.0) < 0.001, "{}", level(30_000.0));
    }
}
