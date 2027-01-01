// SPDX-License-Identifier: GPL-3.0-or-later
//! Lines up a recording of another computer with ours. Both began at their own moment, and no two sound devices run equally fast:
//! over an hour they drift apart by a tenth of a second or more.

use std::f64::consts::{PI, TAU};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use crate::{TakeReader, TakeWriter};

/// A recording in time: when it began and ended on a clock that both share. An end of 0 isn't known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub began: f64,
    pub ended: f64,
    pub frames: u64,
    pub rate: u32,
}

impl Place {
    /// Frames in a second of the shared clock. What a device says about itself counts if the times can't be right.
    fn speed(&self) -> f64 {
        let (seconds, told) = (self.ended - self.began, f64::from(self.rate));
        let speed = self.frames as f64 / seconds;
        if seconds > 30.0 && (speed / told - 1.0).abs() < 0.002 { speed } else { told }
    }
}

const BLOCK: u64 = 1 << 14;
const PHASES: usize = 512;

/// Writes `to` as if it had been recorded together with ours: as long, at the same rate, silent where there is nothing.
/// `progress` gets the part that is done, and returns false to stop.
pub fn fit(from: &Path, theirs: (f64, f64), to: &Path, ours: Place, progress: &mut dyn FnMut(f32) -> bool) -> Result<()> {
    let mut reader = TakeReader::open(from).with_context(|| format!("reading {}", from.display()))?;
    let channels = usize::from(reader.channels);
    ensure!(channels <= 2 && ours.rate > 0, "it isn't a recording of a microphone");
    let theirs = Place { began: theirs.0, ended: theirs.1, frames: reader.frames, rate: reader.rate };
    let (our_speed, their_speed) = (ours.speed(), theirs.speed());
    let place = |n: u64| (n as f64 / our_speed + ours.began - theirs.began) * their_speed;
    ensure!(place(0).is_finite(), "its time is unknown");

    let ratio = (their_speed / our_speed).max(1.0);
    let half = (24.0 * ratio).ceil() as i64;
    let taps = taps(half, 0.47 / ratio);
    let wide = 2 * half as usize;
    let mut writer = TakeWriter::create(to, reader.channels, ours.rate).with_context(|| format!("creating {}", to.display()))?;
    let (mut sound, mut out) = (Vec::new(), Vec::new());
    let mut first = 0;
    while first < ours.frames {
        if !progress(first as f32 / ours.frames as f32) {
            drop(writer);
            let _ = fs::remove_file(to);
            anyhow::bail!("stopped");
        }
        let last = (first + BLOCK).min(ours.frames);
        // All that this block needs, with silence before the beginning and after the end.
        let (low, high) = (place(first).floor() as i64 + 1 - half, place(last).floor() as i64 + 1 + half);
        sound.clear();
        out.clear();
        let (from, until) = (low.clamp(0, reader.frames as i64), high.clamp(0, reader.frames as i64));
        if from < until {
            sound.resize((from - low) as usize * channels, 0.0);
            reader.seek(from as u64)?;
            reader.read((until - from) as usize, &mut sound)?;
            sound.resize((high - low) as usize * channels, 0.0);
            for n in first..last {
                let at = place(n);
                let phase = at.fract().rem_euclid(1.0) * PHASES as f64;
                let (row, rest) = (phase as usize, phase.fract() as f32);
                let (a, b) = (&taps[row * wide..][..wide], &taps[(row + 1) * wide..][..wide]);
                let begin = (at.floor() as i64 + 1 - half - low) as usize * channels;
                let near = &sound[begin..][..wide * channels];
                for c in 0..channels {
                    let heard = near[c..].iter().step_by(channels).zip(a.iter().zip(b));
                    let sum: f32 = heard.map(|(s, (a, b))| s * (a + (b - a) * rest)).sum();
                    out.push((sum * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32);
                }
            }
        } else {
            out.resize((last - first) as usize * channels, 0);
        }
        writer.write(&out)?;
        first = last;
    }
    writer.finish()?;
    Ok(())
}

/// A windowed sinc for each of the places between two samples, and one more to reach the last.
fn taps(half: i64, cut: f64) -> Vec<f32> {
    let row = |phase: usize| {
        let tap = move |j: i64| {
            let x = j as f64 - phase as f64 / PHASES as f64;
            let sinc = if x == 0.0 { 2.0 * cut } else { (TAU * cut * x).sin() / (PI * x) };
            let turn = PI * (x / half as f64).clamp(-1.0, 1.0);
            sinc * (0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos())
        };
        let all: Vec<f64> = (1 - half..=half).map(tap).collect();
        let sum: f64 = all.iter().sum();
        all.into_iter().map(move |t| (t / sum) as f32)
    };
    (0..=PHASES).flat_map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same tone for two devices, whose clocks aren't right, and that began at other moments.
    #[test]
    fn another_computer_is_lined_up() {
        let folder = std::env::temp_dir().join(format!("podbooth-fit-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let heard = |t: f64| (t * 300.0 * TAU).sin() * 0.5 * (t * 0.7).sin();
        for (rate, speed, began, seconds) in
            [(48_000, 48_004.8, 102.5, 40.0), (44_100, 44_095.0, 98.0, 60.0), (96_000, 96_000.0, 100.0, 40.0)]
        {
            let (from, to) = (folder.join(format!("{rate}.wav")), folder.join(format!("{rate}-fit.wav")));
            let frames = (seconds * speed) as u64;
            let mut writer = TakeWriter::create(&from, 1, rate).unwrap();
            let sound: Vec<i32> = (0..frames).map(|n| (heard(began + n as f64 / speed) * 8_388_607.0) as i32).collect();
            writer.write(&sound).unwrap();
            writer.finish().unwrap();
            // Ours: fast by 50 in a million, from 100 to 145.
            let ours = Place { began: 100.0, ended: 145.0, frames: (45.0 * 48_002.4) as u64, rate: 48_000 };
            fit(&from, (began, began + seconds), &to, ours, &mut |_| true).unwrap();
            let (mut reader, mut out) = (TakeReader::open(&to).unwrap(), Vec::new());
            assert_eq!((reader.frames, reader.rate, reader.channels), (ours.frames, 48_000, 1));
            reader.read(ours.frames as usize, &mut out).unwrap();
            let mut worst = 0.0f64;
            for (n, s) in out.iter().enumerate() {
                let t = 100.0 + n as f64 / 48_002.4;
                let inside = t > began + 0.01 && t < began + seconds - 0.01;
                let outside = t < began - 0.01 || t > began + seconds + 0.01;
                if inside || outside {
                    worst = worst.max((f64::from(*s) - if inside { heard(t) } else { 0.0 }).abs());
                }
            }
            assert!(worst < 0.001, "{rate}: {worst}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn times_that_cannot_be_right_are_not_believed() {
        let place = |ended, frames| Place { began: 0.0, ended, frames, rate: 48_000 }.speed();
        assert_eq!(place(0.0, 48_000 * 60), 48_000.0);
        assert_eq!(place(50.0, 48_000 * 60), 48_000.0);
        assert_eq!(place(10.0, 480_010), 48_000.0);
        assert!((place(60.0, 48_001 * 60) - 48_001.0).abs() < 1e-6);
    }
}
