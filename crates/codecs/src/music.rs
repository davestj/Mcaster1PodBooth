// SPDX-License-Identifier: GPL-3.0-or-later
//! Music and jingles: read from any usual file, kept as a recording of our own.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, ensure};
use ebur128::{EbuR128, Mode};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

use crate::{Frame, TakeReader, TakeWriter};

/// Loudness that every sound is brought to, so that 0 dB means as loud as a voice, which has -20
/// on each side.
const LOUDNESS: f64 = -17.0;
/// Seconds. All of it is kept in memory while it plays.
const LONGEST: f64 = 600.0;
/// Frames that [`load`] keeps: 512 MB.
const KEEP: usize = 1 << 26;

/// Left and right of any number of channels, in the order left, right, center, bass, rear.
fn sides(all: &[f32]) -> Frame {
    let (center, rear) = match all.len() {
        0 => return [0.0; 2],
        1 => return [all[0]; 2],
        2 => return [all[0], all[1]],
        3 => (Some(2), None),
        4 => (None, Some(2)),
        5 => (Some(2), Some(3)),
        _ => (Some(2), Some(4)),
    };
    let part = |i: Option<usize>| i.map_or(0.0, |i| all[i] * std::f32::consts::FRAC_1_SQRT_2);
    [all[0] + part(center) + part(rear), all[1] + part(center) + part(rear.map(|r| r + 1))]
}

/// The sound, and its rate.
fn decode(path: &Path) -> Result<(Vec<Frame>, u32)> {
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ending) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ending);
    }
    let mut format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default())?;
    let track = format.default_track(TrackType::Audio).context("there is no sound in it")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).context("its kind of sound is unknown")?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let (mut out, mut part, mut rate) = (Vec::new(), Vec::<f32>::new(), 0);
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let channels = sound.spec().channels().count().max(1);
        rate = sound.spec().rate();
        part.resize(sound.samples_interleaved(), 0.0);
        sound.copy_to_slice_interleaved(&mut part);
        out.extend(part.chunks_exact(channels).map(sides));
        ensure!(out.len() as f64 <= LONGEST * f64::from(rate), "it is longer than 10 minutes");
    }
    ensure!(rate > 0 && !out.is_empty(), "there is no sound in it");
    Ok((out, rate))
}

/// Copies a sound into `folder`, at an even loudness. Returns the name of the file and its seconds.
pub fn import(from: &Path, folder: &Path) -> Result<(String, f64)> {
    let (sound, rate) = decode(from).with_context(|| format!("{} can't be used", from.display()))?;
    let mut meter = EbuR128::new(2, rate, Mode::I)?;
    meter.add_frames_f32(sound.as_flattened())?;
    let peak = sound.as_flattened().iter().fold(0.0f32, |m, s| m.max(s.abs()));
    ensure!(peak > 1e-4, "{} is silent", from.display());
    // Something shorter than 0.4 seconds has no loudness of its own.
    let loudness = Some(meter.loudness_global()?).filter(|l| l.is_finite() && *l > -65.0);
    let gain = loudness.map_or(0.5 / peak, |l| 10f64.powf((LOUDNESS - l) / 20.0) as f32).min(0.98 / peak);
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let name = from.file_stem().map(|n| podbooth_core::slug(&n.to_string_lossy())).unwrap_or_default();
    let file = (1..1000)
        .map(|n| if n == 1 { format!("{name}.wav") } else { format!("{name}-{n}.wav") })
        .find(|f| !folder.join(f).exists())
        .context("there are too many sounds of this name")?;
    let mut writer = TakeWriter::create(&folder.join(&file), 2, rate)?;
    let whole: Vec<i32> = sound.as_flattened().iter().map(|s| (s * gain * 8_388_607.0) as i32).collect();
    writer.write(&whole)?;
    writer.finish()?;
    Ok((file, sound.len() as f64 / f64::from(rate)))
}

type Kept = ((PathBuf, u32), Arc<Vec<Frame>>);

/// A sound from [`import`] at another rate. The last ones stay in memory.
pub fn load(path: &Path, rate: u32) -> Result<Arc<Vec<Frame>>> {
    static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    let key = (path.to_owned(), rate);
    let kept = |all: &[Kept]| all.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone());
    if let Some(sound) = kept(&KEPT.lock().unwrap_or_else(PoisonError::into_inner)) {
        return Ok(sound);
    }
    let read = || -> Result<Vec<Frame>> {
        let mut reader = TakeReader::open(path)?;
        ensure!(reader.channels <= 2 && reader.frames as f64 <= LONGEST * f64::from(reader.rate), "it isn't one of our sounds");
        let mut sound = Vec::new();
        reader.read(reader.frames as usize, &mut sound)?;
        // Sounds from before this kept both sides have one channel.
        let sound = sound.chunks_exact(usize::from(reader.channels)).map(sides).collect();
        Ok(resample(sound, reader.rate, rate))
    };
    let sound = Arc::new(read().map_err(|e| anyhow!("the sound {} can't be read: {e:#}", path.display()))?);
    let mut all = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    while !all.is_empty() && all.iter().map(|(_, s)| s.len()).sum::<usize>() + sound.len() > KEEP {
        all.remove(0);
    }
    all.push((key, sound.clone()));
    Ok(sound)
}

/// With a windowed sinc for each of the places between two samples that occur.
fn resample(sound: Vec<Frame>, from: u32, to: u32) -> Vec<Frame> {
    if from == to {
        return sound;
    }
    let gcd = |mut a: u32, mut b: u32| {
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let common = gcd(from, to);
    let (up, down) = (u64::from(to / common), u64::from(from / common));
    let ratio = (f64::from(from) / f64::from(to)).max(1.0);
    let half = (24.0 * ratio).ceil() as i64;
    let cut = 0.47 / ratio;
    let taps: Vec<Vec<f32>> = (0..up)
        .map(|phase| {
            let tap = |j: i64| {
                let x = j as f64 - phase as f64 / up as f64;
                let sinc =
                    if x == 0.0 { 2.0 * cut } else { (std::f64::consts::TAU * cut * x).sin() / (std::f64::consts::PI * x) };
                let turn = std::f64::consts::PI * (x / half as f64).clamp(-1.0, 1.0);
                sinc * (0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos())
            };
            let all: Vec<f64> = (1 - half..=half).map(tap).collect();
            let sum: f64 = all.iter().sum();
            all.iter().map(|t| (t / sum) as f32).collect()
        })
        .collect();
    let count = sound.len() as u64 * up / down;
    let place = |k: u64| {
        let (at, phase) = ((k * down / up) as i64, (k * down % up) as usize);
        let sample = |j: i64| usize::try_from(at + j).ok().and_then(|i| sound.get(i)).copied().unwrap_or_default();
        (1 - half..=half).zip(&taps[phase]).fold([0.0; 2], |[l, r], (j, t)| {
            let [a, b] = sample(j);
            [l + a * t, r + b * t]
        })
    };
    (0..count).map(place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_what_is_heard() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (22_050, 48_000), (48_000, 96_000), (96_000, 44_100)] {
            let tone = |rate: u32, hz: f64| -> Vec<Frame> {
                (0..rate).map(|i| [(f64::from(i) * hz / f64::from(rate) * std::f64::consts::TAU).sin() as f32, 0.0]).collect()
            };
            let out = resample(tone(from, 1000.0), from, to);
            assert_eq!(out.len(), to as usize);
            let n = to as usize / 10;
            let error = out[n..9 * n].iter().zip(&tone(to, 1000.0)[n..]).fold(0.0f32, |m, (a, b)| m.max((a[0] - b[0]).abs()));
            assert!(out.iter().all(|f| f[1] == 0.0));
            assert!(error < 0.001, "{from} to {to}: {error}");
        }
        // Above what the new rate can hold, nothing may fold back.
        let high: Vec<Frame> = (0..96_000).map(|i| [(f64::from(i) * 0.3 * std::f64::consts::TAU).sin() as f32; 2]).collect();
        assert!(resample(high, 96_000, 44_100)[5000..40_000].iter().all(|s| s[0].abs() < 0.001));
    }

    /// The Mac's own converter makes the files; without it this test says nothing.
    #[test]
    fn usual_files_are_read() {
        let folder = std::env::temp_dir().join(format!("podbooth-music-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let tone = "sine=frequency=440:sample_rate=44100:duration=2";
        for ending in ["mp3", "m4a", "flac", "wav", "aiff", "ogg"] {
            let file = folder.join(format!("My Jingle.{ending}"));
            let mut ffmpeg = std::process::Command::new("ffmpeg");
            let made =
                ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", tone, "-af", "pan=stereo|c0=c0|c1=0*c0"]).arg(&file).output();
            if !made.is_ok_and(|m| m.status.success()) {
                continue;
            }
            let (name, seconds) = import(&file, &folder.join("sounds")).unwrap_or_else(|e| panic!("{ending}: {e:#}"));
            assert!(name.starts_with("my-jingle") && (seconds - 2.0).abs() < 0.06, "{ending}: {name} of {seconds} s");
            let sound = load(&folder.join("sounds").join(&name), 48_000).unwrap();
            // A second of it, past what a decoder adds at the beginning.
            let part = &sound[24_000..72_000];
            let level = |side: usize| (part.iter().map(|f| f[side].powi(2)).sum::<f32>() / 48_000.0).sqrt();
            assert!((0.05..0.2).contains(&level(0)) && level(1) < level(0) / 50.0, "{ending}: {} {}", level(0), level(1));
        }
        let text = folder.join("notes.mp3");
        std::fs::write(&text, "no music").unwrap();
        assert!(import(&text, &folder).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
