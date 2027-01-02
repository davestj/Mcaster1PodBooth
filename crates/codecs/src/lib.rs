// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound files: recordings in, a finished episode out.
#![forbid(unsafe_code)]

mod finish;
mod fit;
mod music;
mod tags;
mod wav;

pub use finish::{Finished, LOUDNESS, PEAK, finish, master};
pub use fit::{Place, fit};
pub use music::{import, load};
pub use tags::{Chapter, Tags};
pub use wav::{TakeReader, TakeWriter};

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use podbooth_core::{Clip, Episode, Show, Span, Take, Voice};
use podbooth_dsp::{Chain, Ducker, Profile, TARGET};

/// Left and right at one moment.
pub type Frame = [f32; 2];

/// The highest sample in each of `count` equal parts of a recording, for drawing it.
pub fn outline(path: &Path, count: usize) -> Result<Vec<f32>> {
    let mut reader = TakeReader::open(path)?;
    let (mut parts, mut sound) = (vec![0.0f32; count.max(1)], Vec::new());
    let (total, last, channels) = (reader.frames.max(1), count.max(1) - 1, usize::from(reader.channels));
    let mut at = 0u64;
    loop {
        sound.clear();
        if reader.read(1 << 14, &mut sound)? == 0 {
            return Ok(parts);
        }
        for frame in sound.chunks_exact(channels) {
            let part = ((at * count as u64 / total) as usize).min(last);
            parts[part] = frame.iter().fold(parts[part], |m, s| m.max(s.abs()));
            at += 1;
        }
    }
}

/// From a moment in the recording to the same one without what was cut. Inside a cut, its end.
pub fn after_cuts(pieces: &[Span], at: f64) -> f64 {
    pieces.iter().map(|(from, to)| (at.min(*to) - from).max(0.0)).sum()
}

/// The way back from [`after_cuts`].
pub fn before_cuts(pieces: &[Span], mut at: f64) -> f64 {
    for (from, to) in pieces {
        if at < to - from {
            return from + at;
        }
        at -= to - from;
    }
    pieces.last().map_or(0.0, |(_, to)| *to)
}

/// Music, where it is, and how loud.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    pub path: PathBuf,
    /// In dB.
    pub gain: f32,
    pub seconds: f64,
}

/// What to play or to finish: recordings, music, and what is done to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub files: Vec<(PathBuf, Voice)>,
    /// What to keep, in order.
    pub pieces: Vec<Span>,
    /// Seconds.
    pub fade_in: f64,
    pub fade_out: f64,
    pub intro: Option<Music>,
    pub outro: Option<Music>,
    pub background: Option<Music>,
    /// Seconds of intro and outro that people talk over.
    pub overlap: f64,
    /// Sounds at moments of the recording.
    pub cues: Vec<(f64, Music)>,
}

impl Sound {
    pub fn new(show: &Show, episode: &Episode, take: &Take) -> Self {
        let voices = take.tracks.iter().map(|t| t.voice.clone());
        let music = |clip: &Clip| Music { path: show.sound(&clip.file), gain: clip.gain, seconds: clip.seconds };
        let of = |file: &str| show.clip(file).filter(|_| !episode.info.bare).map(music);
        let pieces = take.pieces();
        let cues = take.cues.iter().filter(|c| pieces.iter().any(|(a, b)| (*a..*b).contains(&c.at)));
        Self {
            files: episode.paths(take).into_iter().zip(voices).collect(),
            fade_in: take.fade_in,
            fade_out: take.fade_out,
            intro: of(&show.info.music.intro),
            outro: of(&show.info.music.outro),
            background: of(&show.info.music.background),
            overlap: show.info.music.overlap,
            cues: cues.map(|c| (c.at, music(&c.clip))).collect(),
            pieces,
        }
    }

    /// Recordings as they are.
    pub fn plain(files: &[PathBuf]) -> Self {
        Self {
            files: files.iter().map(|f| (f.clone(), Voice::default())).collect(),
            pieces: vec![(0.0, f64::INFINITY)],
            fade_in: 0.0,
            fade_out: 0.0,
            intro: None,
            outro: None,
            background: None,
            overlap: 0.0,
            cues: Vec::new(),
        }
    }

    fn talk(&self) -> f64 {
        self.pieces.iter().map(|(a, b)| b - a).sum()
    }

    /// Seconds that a piece of music is heard alone.
    fn alone(&self, music: Option<&Music>) -> f64 {
        music.map_or(0.0, |m| m.seconds - self.overlap.min(m.seconds).min(self.talk() / 2.0).max(0.0))
    }

    /// Seconds before the voices begin.
    pub fn lead(&self) -> f64 {
        self.alone(self.intro.as_ref())
    }

    /// Of all of it.
    pub fn seconds(&self) -> f64 {
        self.lead() + self.talk() + self.alone(self.outro.as_ref())
    }
}

/// A piece of music at its place in the finished sound.
struct Bed {
    sound: Arc<Vec<Frame>>,
    from: u64,
    to: u64,
    gain: f32,
    /// Frames of fading at both ends.
    fade: f32,
    /// Below voices. Otherwise it stays as loud as it is.
    ducks: bool,
}

impl Bed {
    /// Begins again when it is over.
    fn at(&self, frame: u64) -> Frame {
        if !(self.from..self.to).contains(&frame) || self.sound.is_empty() {
            return [0.0; 2];
        }
        let (begun, left) = (frame - self.from, self.to - frame);
        let edge = (begun.min(left) as f32 / self.fade).min(1.0);
        self.sound[(begun % self.sound.len() as u64) as usize].map(|s| s * self.gain * edge)
    }
}

/// All microphones of a take, each at its place and with its effects, and the music in stereo,
/// without what was cut.
pub struct Mix {
    lanes: Vec<Lane>,
    beds: Vec<Bed>,
    ducker: Ducker,
    /// Of the voices, in dBFS.
    level: f32,
    pub rate: u32,
    /// All of it, without the cuts and with the music.
    pub frames: u64,
    /// Before the voices begin, and while they talk.
    lead: u64,
    talk: u64,
    at: u64,
    fade_in: f32,
    fade_out: f32,
}

impl Mix {
    pub fn open(sound: &Sound) -> Result<Self> {
        let open = |(f, v): &(PathBuf, Voice)| {
            TakeReader::open(f).map(|r| (r, v.clone())).with_context(|| format!("reading {}", f.display()))
        };
        let readers = sound.files.iter().map(open).collect::<Result<Vec<_>>>()?;
        let rate = readers.first().context("the take has no recordings")?.0.rate;
        ensure!(readers.iter().all(|(r, _)| r.rate == rate), "the recordings have different sample rates");
        let length = readers.iter().map(|(r, _)| r.frames).max().unwrap_or(0);
        let round = |s: f64| (s * f64::from(rate)).round() as u64;
        let frame = |s: f64| round(s).min(length);
        let pieces: Vec<_> = sound.pieces.iter().map(|(a, b)| (frame(*a), frame(*b))).filter(|(a, b)| a < b).collect();
        let talk: u64 = pieces.iter().map(|(a, b)| b - a).sum();
        let music = sound.intro.is_some() || sound.outro.is_some() || sound.background.is_some() || !sound.cues.is_empty();
        let lane = |(reader, voice)| Lane::new(reader, voice, pieces.clone(), length, music);
        let lanes = readers.into_iter().map(lane).collect::<Result<Vec<_>>>()?;
        let level = lanes.iter().filter_map(Lane::level).reduce(f32::max).unwrap_or(TARGET);

        let lead = round(sound.lead());
        let frames = lead + talk + round(sound.alone(sound.outro.as_ref()));
        let mut beds = Vec::new();
        let mut lay = |m: &Music, from: u64, to: Option<u64>, fade: f32, ducks: bool| -> Result<()> {
            let loaded = load(&m.path, rate)?;
            let to = to.unwrap_or(from + (loaded.len() as u64).min(round(m.seconds))).min(frames);
            let gain = 10f32.powf((m.gain + level - TARGET) / 20.0);
            beds.push(Bed { sound: loaded, from, to, gain, fade: (fade * rate as f32).max(1.0), ducks });
            Ok(())
        };
        if let Some(m) = &sound.intro {
            lay(m, 0, None, 0.02, true)?;
        }
        if let Some(m) = &sound.outro {
            lay(m, frames - round(m.seconds).min(frames), Some(frames), 0.02, true)?;
        }
        if let Some(m) = &sound.background {
            lay(m, lead, Some(lead + talk), 1.5, true)?;
        }
        for (at, m) in &sound.cues {
            lay(m, lead + round(after_cuts(&sound.pieces, *at)), None, 0.02, false)?;
        }
        let [fade_in, fade_out] = [sound.fade_in, sound.fade_out].map(|s| (s * f64::from(rate)) as f32);
        let ducker = Ducker::new(level, rate);
        Ok(Self { lanes, beds, ducker, level, rate, frames, lead, talk, at: 0, fade_in, fade_out })
    }

    /// Counted without the cuts, and from the beginning of the music.
    pub fn seek(&mut self, frame: u64) -> Result<()> {
        self.at = frame.min(self.frames);
        self.ducker = Ducker::new(self.level, self.rate);
        let voice = self.at.saturating_sub(self.lead).min(self.talk);
        self.lanes.iter_mut().try_for_each(|l| l.seek(voice))
    }

    /// The next part. Empty at the end.
    pub fn read(&mut self, frames: usize) -> Result<Vec<Frame>> {
        let mut talk = vec![0.0; (self.frames - self.at).min(frames as u64) as usize];
        // The part of it that has voices.
        let place = |frame: u64| (frame.saturating_sub(self.at) as usize).min(talk.len());
        let mut out: Vec<Frame> = vec![[0.0; 2]; talk.len()];
        let voices = place(self.lead)..place(self.lead + self.talk);
        for lane in &mut self.lanes {
            lane.add(&mut talk[voices.clone()], &mut out[voices.clone()])?;
        }
        if !self.beds.is_empty() {
            for ((frame, voice), at) in out.iter_mut().zip(&talk).zip(self.at..) {
                let duck = self.ducker.feed(*voice);
                for bed in &self.beds {
                    let part = if bed.ducks { duck } else { 1.0 };
                    frame.iter_mut().zip(bed.at(at)).for_each(|(s, music)| *s += music * part);
                }
            }
        }
        let left = (self.frames - self.at) as f32;
        for (i, frame) in out.iter_mut().enumerate() {
            let part = ((self.at as f32 + i as f32) / self.fade_in.max(1.0)).min((left - i as f32) / self.fade_out.max(1.0));
            if part < 1.0 {
                let gain = (part * std::f32::consts::FRAC_PI_2).sin().powi(2);
                frame.iter_mut().for_each(|s| *s *= gain);
            }
        }
        self.at += out.len() as u64;
        Ok(out)
    }
}

/// How loud a voice is on both sides. Moving it leaves it as loud as it was.
fn sides_of(side: f32) -> [f32; 2] {
    if side == 0.0 {
        return [1.0; 2];
    }
    let turn = (side.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    [turn.cos().max(0.0), turn.sin()].map(|s| s * std::f32::consts::SQRT_2)
}

/// One microphone.
struct Lane {
    cutter: Cutter,
    voice: Voice,
    profile: Profile,
    chain: Chain,
    /// For each side.
    ready: Vec<VecDeque<f32>>,
    skip: usize,
}

impl Lane {
    fn new(mut reader: TakeReader, voice: Voice, pieces: Vec<(u64, u64)>, length: u64, music: bool) -> Result<Self> {
        let profile = if music || Chain::needs_profile(&voice) { study(&mut reader)? } else { Profile::default() };
        let (rate, sides) = (reader.rate, sides(&reader));
        let mut lane = Self {
            chain: Chain::new(&voice, &profile, rate, sides),
            cutter: Cutter {
                reader,
                length,
                pieces,
                piece: 0,
                at: 0,
                tail: Vec::new(),
                fade: rate as usize / 100,
                hushed: voice.hushed.iter().map(|(a, b)| (a * f64::from(rate), b * f64::from(rate))).collect(),
                one: Vec::new(),
            },
            voice,
            profile,
            ready: vec![VecDeque::new(); sides],
            skip: 0,
        };
        lane.seek(0)?;
        Ok(lane)
    }

    /// How loud the voice comes out, in dBFS.
    fn level(&self) -> Option<f32> {
        let level = self.profile.level.filter(|_| !self.voice.mute)?;
        Some(if self.voice.even { TARGET } else { level } + self.voice.gain)
    }

    fn seek(&mut self, frame: u64) -> Result<()> {
        self.chain = Chain::new(&self.voice, &self.profile, self.cutter.reader.rate, self.ready.len());
        self.skip = self.chain.delay();
        self.ready.iter_mut().for_each(VecDeque::clear);
        self.cutter.seek(frame)
    }

    /// Adds to all voices as one, and to both sides.
    fn add(&mut self, talk: &mut [f32], out: &mut [Frame]) -> Result<()> {
        while self.ready[0].len() < out.len() {
            let mut sound = self.cutter.read(1 << 13)?;
            let end = sound.is_empty();
            if end {
                sound = vec![vec![0.0; self.chain.rest()]; self.ready.len()];
            }
            let done = self.chain.feed(sound);
            let late = self.skip.min(done[0].len());
            self.skip -= late;
            for (ready, done) in self.ready.iter_mut().zip(&done) {
                ready.extend(&done[late..]);
                if end {
                    ready.resize(ready.len().max(out.len()), 0.0);
                }
            }
        }
        let (side, count) = (self.voice.side, out.len());
        if let [one, two] = self.ready.as_mut_slice() {
            // Two sides have their places. Moving them turns the other one down.
            let [left, right] = [(1.0 - side).clamp(0.0, 1.0), (1.0 + side).clamp(0.0, 1.0)];
            for (((one, frame), l), r) in talk.iter_mut().zip(out).zip(one.drain(..count)).zip(two.drain(..count)) {
                let (l, r) = (l * left, r * right);
                *one += (l + r) / 2.0;
                frame[0] += l;
                frame[1] += r;
            }
            return Ok(());
        }
        let [left, right] = sides_of(side);
        for ((one, frame), s) in talk.iter_mut().zip(out).zip(self.ready[0].drain(..count)) {
            *one += s;
            frame[0] += s * left;
            frame[1] += s * right;
        }
        Ok(())
    }
}

/// A recording is of one microphone, or has a left and a right.
fn sides(reader: &TakeReader) -> usize {
    usize::from(reader.channels).min(2)
}

fn split(sound: &[f32], channels: u16, sides: usize) -> Vec<Vec<f32>> {
    (0..sides).map(|side| sound.iter().skip(side).step_by(usize::from(channels)).copied().collect()).collect()
}

/// Listens to moments from all over a recording. The same ones each time, so that an episode
/// sounds as it did in the editor.
fn study(reader: &mut TakeReader) -> Result<Profile> {
    const PLACES: u64 = 240;
    const EACH: usize = 6;
    let size = podbooth_dsp::window(reader.rate);
    let block = size * EACH;
    let places = (reader.frames / block as u64).clamp(1, PLACES);
    let (mut windows, mut sound) = (Vec::new(), Vec::new());
    for i in 0..places {
        reader.seek(i * (reader.frames / places))?;
        sound.clear();
        reader.read(block, &mut sound)?;
        for side in split(&sound, reader.channels, sides(reader)) {
            windows.extend(side.chunks_exact(size).map(<[f32]>::to_vec));
        }
    }
    Ok(Profile::new(&windows))
}

/// One recording without what was cut.
struct Cutter {
    reader: TakeReader,
    /// Of the longest recording of the take.
    length: u64,
    pieces: Vec<(u64, u64)>,
    piece: usize,
    at: u64,
    /// The sound that a cut interrupted fades out below what follows, so that no cut clicks.
    tail: Vec<VecDeque<f32>>,
    fade: usize,
    /// Silent from one frame to another.
    hushed: Vec<Span>,
    one: Vec<f32>,
}

impl Cutter {
    fn seek(&mut self, frame: u64) -> Result<()> {
        let mut left = frame;
        self.tail.clear();
        self.piece = self.pieces.len();
        for (i, (from, to)) in self.pieces.iter().enumerate() {
            if left < to - from {
                (self.piece, self.at) = (i, from + left);
                break;
            }
            left -= to - from;
        }
        if frame == 0 && self.at > 0 {
            self.tail = vec![vec![0.0; self.fade].into(); sides(&self.reader)];
        }
        self.move_to(self.at)
    }

    fn move_to(&mut self, frame: u64) -> Result<()> {
        self.at = frame;
        self.reader.seek(frame).context("moving in a recording")
    }

    /// The next part, for each side. Nothing at the end.
    fn read(&mut self, frames: usize) -> Result<Vec<Vec<f32>>> {
        while let Some((_, end)) = self.pieces.get(self.piece).copied() {
            if self.at >= end {
                self.piece += 1;
                if let Some((from, _)) = self.pieces.get(self.piece).copied() {
                    self.tail = self.raw(self.fade)?.into_iter().map(VecDeque::from).collect();
                    self.move_to(from)?;
                }
                continue;
            }
            let count = frames.min((end - self.at) as usize);
            let mut out = self.raw(count)?;
            let steps = self.fade as f32 + 1.0;
            for (side, tail) in out.iter_mut().zip(&mut self.tail) {
                for s in side {
                    let old = tail.len() as f32 / steps;
                    let Some(tail) = tail.pop_front() else { break };
                    *s = *s * (1.0 - old) + tail * old;
                }
            }
            if self.piece + 1 == self.pieces.len() && end < self.length {
                for (s, at) in out.iter_mut().flat_map(|side| side.iter_mut().zip(self.at..)) {
                    *s *= ((end - at) as f32 / steps).min(1.0);
                }
            }
            self.at += count as u64;
            return Ok(out);
        }
        Ok(Vec::new())
    }

    /// Silence follows a recording that is shorter than the others.
    fn raw(&mut self, frames: usize) -> Result<Vec<Vec<f32>>> {
        self.one.clear();
        self.reader.read(frames, &mut self.one)?;
        let mut out = split(&self.one, self.reader.channels, sides(&self.reader));
        out.iter_mut().for_each(|side| side.resize(frames, 0.0));
        let (begin, end, fade) = (self.at as f64, self.at as f64 + frames as f64, self.fade as f64);
        for (from, to) in self.hushed.iter().filter(|(from, to)| *from < end + fade && *to > begin - fade) {
            // Fades before it and after it, so that nothing of it is heard.
            for (i, at) in (0..frames).map(|i| (i, begin + i as f64)) {
                let gain = ((from - at).max(at - to) / fade).clamp(0.0, 1.0) as f32;
                out.iter_mut().for_each(|side| side[i] *= gain);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of a sound that is the same on both sides.
    fn left(sound: Vec<Frame>) -> Vec<f32> {
        assert!(sound.iter().all(|[l, r]| l == r));
        sound.into_iter().map(|[l, _]| l).collect()
    }

    #[test]
    fn voices_go_to_their_place_and_music_keeps_its_sides() {
        let folder = std::env::temp_dir().join(format!("podbooth-sides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = |name: &str, channels: u16, sound: Vec<i32>| {
            let path = folder.join(name);
            let mut writer = TakeWriter::create(&path, channels, 48_000).unwrap();
            writer.write(&sound).unwrap();
            writer.finish().unwrap();
            path
        };
        let voice = file("voice.wav", 1, vec![0; 96_000]);
        let talker = file("talker.wav", 1, vec![800_000; 48_000]);
        for (side, l, r) in [(-1.0, 1.414, 0.0), (0.0, 1.0, 1.0), (1.0, 0.0, 1.414), (0.5, 0.541, 1.307)] {
            let mut sound = Sound::plain(std::slice::from_ref(&talker));
            sound.files[0].1.side = side;
            let frame = Mix::open(&sound).unwrap().read(48_000).unwrap()[24_000].map(|s| s * 8_388_608.0 / 800_000.0);
            assert!((frame[0] - l).abs() < 0.001 && (frame[1] - r).abs() < 0.001, "{side}: {frame:?}");
        }
        // A mixer, louder on the left, stays as it was recorded, also with effects and after a cut.
        let mixer = file("mixer.wav", 2, [800_000, 400_000].repeat(48_000));
        for (side, l, r) in [(0.0, 1.0, 0.5), (-1.0, 1.0, 0.0), (0.5, 0.5, 0.5)] {
            let mut sound = Sound { pieces: vec![(0.0, 0.2), (0.4, 1.0)], ..Sound::plain(std::slice::from_ref(&mixer)) };
            sound.files[0].1 = Voice { side, noise: 1.0, even: true, ..Voice::default() };
            let all = Mix::open(&sound).unwrap().read(48_000).unwrap();
            assert_eq!(all.len(), 38_400);
            let frame = all[24_000].map(|s| s * 8_388_608.0 / 800_000.0);
            assert!((frame[0] - l).abs() < 0.001 && (frame[1] - r).abs() < 0.001, "{side}: {frame:?}");
        }
        // Only on the left, and one from before sounds were kept in stereo.
        let wide = file("wide.wav", 2, [800_000, 0].repeat(48_000));
        let old = file("old.wav", 1, vec![800_000; 48_000]);
        let cue = |path| Music { path, gain: 0.0, seconds: 1.0 };
        let sound = Sound { pieces: vec![(0.0, 2.0)], cues: vec![(0.0, cue(wide)), (1.0, cue(old))], ..Sound::plain(&[voice]) };
        let all = Mix::open(&sound).unwrap().read(96_000).unwrap();
        assert!(all[24_000][0] > 0.05 && all[24_000][1] == 0.0, "{:?}", all[24_000]);
        assert!(all[72_000][0] > 0.05 && all[72_000][0] == all[72_000][1], "{:?}", all[72_000]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn times_go_both_ways() {
        let pieces = [(1.0, 2.0), (5.0, 8.0)];
        for (with, without) in [(1.0, 0.0), (1.5, 0.5), (5.0, 1.0), (7.0, 3.0)] {
            assert_eq!((after_cuts(&pieces, with), before_cuts(&pieces, without)), (without, with));
        }
        assert_eq!(after_cuts(&pieces, 3.0), 1.0);
        assert_eq!(before_cuts(&pieces, 99.0), 8.0);
    }

    #[test]
    fn music_leads_in_and_goes_down_below_voices() {
        let folder = std::env::temp_dir().join(format!("podbooth-beds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let rate = 48_000;
        let tone = |name: &str, seconds: f64, sound: &dyn Fn(f64) -> f64| {
            let path = folder.join(name);
            let mut writer = TakeWriter::create(&path, 1, rate).unwrap();
            let all: Vec<i32> =
                (0..(seconds * f64::from(rate)) as u32).map(|i| (sound(f64::from(i) / f64::from(rate)) * 8e6) as i32).collect();
            writer.write(&all).unwrap();
            writer.finish().unwrap();
            path
        };
        // Someone who talks from second 5 to 10 of 20, and music of another pitch.
        let sine = |hz: f64, t: f64| (t * hz * std::f64::consts::TAU).sin();
        let voice = tone("voice.wav", 20.0, &|t| if (5.0..10.0).contains(&t) { 0.1 * sine(300.0, t) } else { 0.0 });
        let path = tone("music.wav", 6.0, &|t| 0.14 * sine(2000.0, t));
        let music = |gain, seconds| Music { path: path.clone(), gain, seconds };
        let sound = Sound {
            intro: Some(music(0.0, 6.0)),
            outro: Some(music(0.0, 6.0)),
            background: Some(music(-6.0, 6.0)),
            overlap: 2.0,
            cues: vec![(15.0, music(0.0, 1.0))],
            ..Sound::plain(std::slice::from_ref(&voice))
        };
        let sound = Sound { pieces: vec![(0.0, 20.0)], ..sound };
        assert_eq!((sound.lead(), sound.seconds()), (4.0, 28.0));
        let mut mix = Mix::open(&sound).unwrap();
        let mut all = Vec::new();
        loop {
            let part = mix.read(5000).unwrap();
            if part.is_empty() {
                break;
            }
            all.extend(left(part));
        }
        assert_eq!(all.len(), 28 * 48_000);
        // How much of the music's pitch there is, by comparing with it.
        let level = |from: f64| {
            let part = &all[(from * 48_000.0) as usize..][..24_000];
            let sum = |shift: f64| -> f64 {
                part.iter().enumerate().map(|(i, s)| f64::from(*s) * sine(2000.0, i as f64 / 48_000.0 + shift)).sum()
            };
            20.0 * (sum(0.0).hypot(sum(1.0 / 8000.0)) / 12_000.0).log10()
        };
        let (alone, below, talked, cue) = (level(2.0), level(7.5), level(12.0), level(19.2));
        assert!((alone - level(26.0)).abs() < 0.1, "intro and outro are equally loud");
        assert!((alone - below - 6.0).abs() < 0.3, "background is 6 dB lower: {alone} and {below}");
        assert!((below - talked - 14.0).abs() < 0.5, "voices push it down: {below} and {talked}");
        assert!(cue > below + 3.0, "{cue}");
        // From the middle it is the same, once the music has gone down.
        mix.seek(12 * 48_000).unwrap();
        let part = left(mix.read(48_000).unwrap());
        assert!(part[40_000..].iter().zip(&all[12 * 48_000 + 40_000..]).all(|(a, b)| (a - b).abs() < 0.003));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Two microphones of different length; the numbers of the frames are their sound.
    #[test]
    fn cuts_are_exact_and_do_not_click() {
        let folder = std::env::temp_dir().join(format!("podbooth-cuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let files = [folder.join("a.wav"), folder.join("b.wav")];
        for (file, frames) in files.iter().zip([48_000, 30_000]) {
            let mut writer = TakeWriter::create(file, 1, 48_000).unwrap();
            writer.write(&(0..frames).map(|i| i * 64).collect::<Vec<i32>>()).unwrap();
            writer.finish().unwrap();
        }
        let all = |mix: &mut Mix, block| {
            let mut out = Vec::new();
            loop {
                let part = mix.read(block).unwrap();
                if part.is_empty() {
                    return out;
                }
                out.extend(left(part));
            }
        };
        let whole = all(&mut Mix::open(&Sound::plain(&files)).unwrap(), 4096);
        assert_eq!(whole.len(), 48_000);
        let mut sound = Sound { pieces: vec![(0.125, 0.25), (0.5, 0.75), (0.875, 0.9375)], ..Sound::plain(&files) };
        let mut mix = Mix::open(&sound).unwrap();
        let cut = all(&mut mix, 1000);
        assert_eq!((cut.len(), mix.frames), (21_000, 21_000));
        // Past the fades, every sample is the one of the recording.
        for (at, from) in [(3000, 9000), (5999, 11_999), (6480, 24_480), (17_999, 35_999), (19_000, 43_000)] {
            assert_eq!(cut[at], whole[from], "{at}");
        }
        let jump = |s: &[f32]| s.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        // The second microphone ends at 30,000, inside a piece, which is a jump of its own.
        assert!(jump(&cut[..11_000]) < 0.002 && jump(&cut[13_000..]) < 0.002);
        assert!(cut[0].abs() < 0.001 && cut[20_999].abs() < 0.002);
        assert_eq!(all(&mut mix, 7), [], "it stays at the end");
        mix.seek(7000).unwrap();
        assert_eq!(all(&mut mix, 333), cut[7000..], "the size of the parts makes no difference");

        // A cough of the first microphone. The second one goes on, and so does the time.
        sound.files[0].1.hushed = vec![(0.15, 0.2), (0.6, 0.7)];
        let mut mix = Mix::open(&sound).unwrap();
        let hushed = all(&mut mix, 1000);
        assert_eq!((hushed.len(), hushed[500], hushed[19_000]), (21_000, cut[500], cut[19_000]));
        for (at, from) in [(1300, 7300), (3500, 9500), (10_800 + 1000, 28_800 + 1000)] {
            assert!((hushed[at] - whole[from] / 2.0).abs() < 0.0001, "{at}");
        }
        assert!(jump(&hushed[..11_000]) < 0.002);
        mix.seek(7000).unwrap();
        assert_eq!(all(&mut mix, 333), hushed[7000..]);

        // With every effect it stays as long as it was, wherever it is begun.
        for (_, voice) in &mut sound.files {
            *voice = Voice { low_cut: true, even: true, noise: 1.0, ..Voice::default() };
        }
        let mut mix = Mix::open(&sound).unwrap();
        assert_eq!(all(&mut mix, 1000).len(), 21_000);
        mix.seek(20_990).unwrap();
        assert_eq!(all(&mut mix, 1000).len(), 10);
        let faded = Sound { fade_in: 0.1, fade_out: 0.2, ..Sound::plain(&files) };
        let faded = all(&mut Mix::open(&faded).unwrap(), 777);
        let part = |at: usize| faded[at] / whole[at];
        assert!((part(2400) - 0.5).abs() < 0.001 && (part(43_200) - 0.5).abs() < 0.001 && part(20_000) == 1.0);
        assert!(faded[47_999].abs() < 1e-6);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
