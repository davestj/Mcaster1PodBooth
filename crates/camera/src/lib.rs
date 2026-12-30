// SPDX-License-Identifier: GPL-3.0-or-later
//! Cameras. Each one runs by itself: it leaves a small picture for the window, and writes the full one to disk with the
//! chip of the computer. A file is written in fragments of a second, so a crash costs no more than that.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;

#[cfg(target_os = "macos")]
#[path = "macos_file.rs"]
mod file;

#[cfg(target_os = "macos")]
#[path = "macos_movie.rs"]
mod movie;

#[cfg(not(target_os = "macos"))]
mod movie {
    pub fn make(_: &crate::Movie, _: &std::path::Path, _: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
        Err("video works only on macOS so far".into())
    }
}

/// Writes an MP4. `progress` goes from 0 to 1 and stops the work by returning false.
pub use movie::make;

#[cfg(not(target_os = "macos"))]
mod file {
    use crate::Picture;
    use std::path::Path;

    pub enum File {}
    pub enum Pictures {}

    impl File {
        pub fn open(_: &Path) -> Result<Self, String> {
            Err("video works only on macOS so far".into())
        }

        pub fn pictures(&self, _: f64) -> Result<Pictures, String> {
            match *self {}
        }
    }

    impl Pictures {
        pub fn next(&mut self, _: impl Fn(f64) -> bool) -> Result<Option<(f64, Option<Picture>)>, String> {
            match *self {}
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::{Device, Shared};
    use std::{path::Path, sync::Arc};

    pub const WORKS: bool = false;

    pub fn cameras() -> Vec<Device> {
        Vec::new()
    }

    pub enum Running {}

    impl Running {
        pub fn start(_: &str, _: &Arc<Shared>) -> Result<Self, String> {
            Err("cameras work only on macOS so far".into())
        }

        pub fn record(&self, _: &Path) -> Result<(), String> {
            match *self {}
        }

        pub fn stop(&self) {
            match *self {}
        }

        pub fn problem(&self) -> Option<String> {
            match *self {}
        }
    }
}

mod compose;
mod film;

pub use compose::{cells, middle};
pub use film::Film;

/// Doesn't switch anything on. `WORKS` is false where this system has no cameras for us yet.
pub use system::{WORKS, cameras};

/// Bytes that are free on the disk of a folder, if the system tells.
pub fn free(folder: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let disk = rustix::fs::statvfs(folder).ok()?;
        Some(disk.f_bavail * disk.f_frsize)
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        None
    }
}

/// Sends the list every few seconds, until the receiver is dropped.
pub fn watch() -> Receiver<Vec<Device>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        loop {
            let now = cameras();
            if tx.send(now).is_err() || !WORKS {
                return;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    rx
}

/// Of the small picture.
const PREVIEW_WIDTH: usize = 640;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// Rows of red, green, blue and alpha, from the top.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    /// Counts up, to tell a new one from one that is known.
    pub number: u64,
}

/// Of a finished video.
pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;
pub const FPS: i32 = 30;

/// One film, or up to four that are seen together, at their place in the finished video, in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub from: f64,
    pub to: f64,
    /// Each film, and the second of it that is seen at `from`.
    pub films: Vec<(PathBuf, f64)>,
}

/// A small picture over the video, for a while. `from` and `to` are seconds of the video, `x` and `y` its left upper corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub from: f64,
    pub to: f64,
    pub picture: Picture,
    pub x: usize,
    pub y: usize,
}

/// What a finished video is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Movie {
    /// Finished sound in a file of its own, as long as the video.
    pub sound: PathBuf,
    pub rate: u32,
    pub seconds: f64,
    /// In order. Between them, the last picture stays.
    pub shots: Vec<Shot>,
    /// For the time before the first and after the last, in the size of the video.
    pub cover: Option<Picture>,
    pub labels: Vec<Label>,
    pub quality: Quality,
}

/// How the finished video is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    pub width: usize,
    pub height: usize,
    /// For each second of the picture and of the sound.
    pub bits: u32,
    pub sound_bits: u32,
}

impl Quality {
    pub const FULL: Self = Self { width: WIDTH, height: HEIGHT, bits: 12_000_000, sound_bits: 192_000 };
    pub const WEB: Self = Self { width: 1280, height: 720, bits: 2_500_000, sound_bits: 128_000 };

    /// About how large a video becomes.
    pub fn bytes(self, seconds: f64) -> u64 {
        (seconds * f64::from(self.bits + self.sound_bits) / 8.0) as u64
    }
}

/// A finished file.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// When its first picture was taken.
    pub started: Instant,
    pub seconds: f64,
    pub frames: u64,
    /// Pictures that came too fast for the chip or the disk.
    pub lost: u64,
}

#[derive(Default)]
struct Shared(Mutex<State>);

#[derive(Default)]
struct State {
    newest: Option<Arc<Picture>>,
    /// Width and height of the full picture.
    size: (usize, usize),
    since: Option<Instant>,
    #[cfg(target_os = "macos")]
    writer: Option<system::Writer>,
    /// Of the file being written, once its first picture is there.
    started: Option<Instant>,
    finished: Option<Result<Clip, String>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A camera that is on. Goes off when dropped, and completes its file before.
pub struct Camera {
    running: system::Running,
    shared: Arc<Shared>,
}

impl Camera {
    /// Can take seconds, or until the user has answered whether we may.
    pub fn open(id: &str) -> Result<Self, String> {
        let shared = Arc::default();
        let running = system::Running::start(id, &shared)?;
        Ok(Self { running, shared })
    }

    /// The newest small picture, if there is one after `number`.
    pub fn after(&self, number: u64) -> Option<Arc<Picture>> {
        self.shared.lock().newest.as_ref().filter(|p| p.number > number).cloned()
    }

    /// Width and height of what is recorded. Zero until the first picture.
    pub fn size(&self) -> (usize, usize) {
        self.shared.lock().size
    }

    /// Why no more pictures come. It has to be opened again.
    pub fn problem(&self) -> Option<String> {
        self.running.problem()
    }

    /// Begins a new file with the next picture. There must be none under that name.
    pub fn record(&self, path: &Path) -> Result<(), String> {
        self.running.record(path)
    }

    /// When the first picture of the file was taken.
    pub fn started(&self) -> Option<Instant> {
        self.shared.lock().started
    }

    /// Completes the file. [`Camera::finished`] tells when that is done.
    pub fn stop(&self) {
        self.running.stop();
    }

    /// Once for each file.
    pub fn finished(&self) -> Option<Result<Clip, String>> {
        self.shared.lock().finished.take()
    }
}

/// Makes a small picture out of the two planes that cameras send: brightness, and color at half the size.
/// `full` says that brightness uses all 256 steps.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn small(luma: (&[u8], usize), chroma: (&[u8], usize), (width, height): (usize, usize), full: bool) -> Option<Picture> {
    let step = width.div_ceil(PREVIEW_WIDTH).max(1);
    let (w, h) = (width / step, height / step);
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (x, y) = (x * step, y * step);
            let bright = f32::from(*luma.0.get(y * luma.1 + x)?);
            let at = y / 2 * chroma.1 + x / 2 * 2;
            let (cb, cr) = (f32::from(*chroma.0.get(at)?) - 128.0, f32::from(*chroma.0.get(at + 1)?) - 128.0);
            // BT.709, which cameras use from 720 lines on.
            let (l, c) = if full { (bright, 1.0) } else { ((bright - 16.0) * 255.0 / 219.0, 255.0 / 224.0) };
            let rgb = [l + 1.5748 * c * cr, l - 0.1873 * c * cb - 0.4681 * c * cr, l + 1.8556 * c * cb];
            data.extend(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8));
            data.push(255);
        }
    }
    Some(Picture { width: w, height: h, data, number: 0 })
}

/// The way back from [`small`], in full size and the usual range. Sides have to be even.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn planes(picture: &Picture) -> Option<(Vec<u8>, Vec<u8>)> {
    let (width, height) = (picture.width, picture.height);
    if width % 2 + height % 2 > 0 || picture.data.len() != width * height * 4 {
        return None;
    }
    let pixel = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        compose::yuv([picture.data[at], picture.data[at + 1], picture.data[at + 2]])
    };
    let mut luma = Vec::with_capacity(width * height);
    let mut chroma = Vec::with_capacity(width * height / 2);
    for y in 0..height {
        luma.extend((0..width).map(|x| pixel(x, y)[0].round() as u8));
    }
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let four = [pixel(x, y), pixel(x + 1, y), pixel(x, y + 1), pixel(x + 1, y + 1)];
            chroma.extend([1, 2].map(|c| (four.iter().map(|p| p[c]).sum::<f32>() / 4.0).round() as u8));
        }
    }
    Some((luma, chroma))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_go_there_and_back() {
        for color in [[13, 35, 66], [255, 196, 46], [255, 255, 255], [0, 0, 0], [21, 101, 192]] {
            let data = [color[0], color[1], color[2], 255].repeat(4);
            let (luma, chroma) = planes(&Picture { width: 2, height: 2, data, number: 0 }).unwrap();
            let back = small((&luma, 2), (&chroma, 2), (2, 2), false).unwrap();
            assert!(back.data.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 2), "{color:?} {:?}", &back.data[..4]);
        }
        assert_eq!(planes(&Picture { width: 3, height: 2, data: vec![0; 24], number: 0 }), None);
    }

    #[test]
    fn colors_come_out_right() {
        // Rows are longer than the picture, as those of cameras are. BT.709 red, in the usual range.
        let (width, height, row) = (1280, 720, 1344);
        let luma = vec![63_u8; row * height];
        let chroma: Vec<u8> = [102_u8, 240].repeat(row * height / 4);
        let picture = small((&luma, row), (&chroma, row), (width, height), false).unwrap();
        assert_eq!((picture.width, picture.height, picture.data.len()), (640, 360, 640 * 360 * 4));
        let [r, g, b, a] = picture.data[..4] else { panic!() };
        assert!(r >= 253 && g <= 2 && b <= 2 && a == 255, "{r} {g} {b}");
        // White in the full range, and a plane that is too short is no reason to crash.
        let white = small((&[255; 4], 2), (&[128; 2], 2), (2, 2), true).unwrap();
        assert_eq!(white.data, [255; 16]);
        assert_eq!(small((&[255; 3], 2), (&[128; 2], 2), (2, 2), true), None);
    }
}
