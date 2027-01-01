// SPDX-License-Identifier: GPL-3.0-or-later
//! The cameras in Record. They go along with the sound, and whatever happens to one, the sound and the others go on:
//! a camera that fails is opened again and continues in a new file.

use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::TextureHandle;
use podbooth_camera::{Camera, Device};
use serde::{Deserialize, Serialize};

/// Until a camera that failed is tried again.
const AGAIN: Duration = Duration::from_secs(4);
/// New files of one camera in one take, so that a broken one can't go on forever.
const TRIES: u32 = 20;
/// Bytes that stay free on the disk, for the sound.
pub const RESERVE: u64 = 1_000_000_000;
/// Bytes a camera needs for a second, a bit more than what we ask for.
const SPEED: u64 = 1_700_000;

/// What the user has set for a camera.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub on: bool,
    /// Who or what it shows.
    pub name: String,
}

pub enum Sight {
    Opening(Receiver<Result<Camera, String>>),
    On(Camera),
    Broken(Instant),
}

/// A file that is being written.
#[derive(Debug, Clone, PartialEq)]
pub struct Filming {
    pub file: String,
    pub stopping: bool,
    /// Its place on the clock of the take is known.
    pub placed: bool,
}

/// A camera that is on, or should be.
pub struct Eye {
    pub id: String,
    pub sight: Sight,
    pub trouble: Option<String>,
    pub film: Option<Filming>,
    pub tries: u32,
    /// The picture on the screen, and its number.
    pub shown: Option<(TextureHandle, u64)>,
}

impl Eye {
    pub fn open(id: &str) -> Self {
        Self { id: id.to_owned(), sight: Self::opening(id), trouble: None, film: None, tries: 0, shown: None }
    }

    fn opening(id: &str) -> Sight {
        let (tx, rx) = channel();
        let id = id.to_owned();
        std::thread::spawn(move || drop(tx.send(Camera::open(&id))));
        Sight::Opening(rx)
    }

    /// Follows the camera. True if it has just failed.
    pub fn look(&mut self) -> bool {
        let next = match &self.sight {
            Sight::Opening(answer) => match answer.try_recv() {
                Ok(Ok(camera)) => {
                    self.trouble = None;
                    Sight::On(camera)
                }
                Ok(Err(e)) => {
                    self.trouble = Some(e);
                    Sight::Broken(Instant::now())
                }
                Err(_) => return false,
            },
            Sight::On(camera) => {
                let Some(problem) = camera.problem() else { return false };
                self.trouble = Some(problem);
                Sight::Broken(Instant::now())
            }
            Sight::Broken(since) if since.elapsed() > AGAIN => Self::opening(&self.id),
            Sight::Broken(_) => return false,
        };
        let failed = matches!((&self.sight, &next), (Sight::On(_), Sight::Broken(_)));
        close(std::mem::replace(&mut self.sight, next));
        failed
    }

    /// May begin a file now.
    pub fn free(&self) -> bool {
        matches!(self.sight, Sight::On(_)) && self.film.is_none() && self.tries < TRIES
    }
}

/// Switching a camera off takes a moment, and so does completing its file.
pub fn close(sight: Sight) {
    if let Sight::On(camera) = sight {
        std::thread::spawn(move || drop(camera));
    }
}

#[derive(Default)]
pub struct Cameras {
    /// `None` until we have looked.
    pub found: Option<Vec<Device>>,
    pub watch: Option<Receiver<Vec<Device>>>,
    pub eyes: Vec<Eye>,
    /// Bytes on the disk, and when we asked.
    free: Option<(u64, Instant)>,
    /// The disk is so full that only sound is recorded.
    pub full: bool,
}

impl Cameras {
    /// Files are still being written.
    pub fn filming(&self) -> bool {
        self.eyes.iter().any(|e| e.film.is_some())
    }

    /// One that is on gives no picture yet. One that is broken isn't waited for.
    pub fn waking(&self) -> bool {
        self.eyes.iter().any(|e| match &e.sight {
            Sight::Opening(_) => e.trouble.is_none(),
            Sight::On(camera) => camera.size().0 == 0,
            Sight::Broken(_) => false,
        })
    }

    pub fn measure(&mut self, folder: &Path) {
        if self.free.is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(2)) {
            self.free = podbooth_camera::free(folder).map(|f| (f, Instant::now()));
        }
    }

    /// Bytes that are free.
    pub fn free(&mut self, folder: &Path) -> Option<u64> {
        self.measure(folder);
        self.free.map(|f| f.0)
    }

    pub fn tight(&self) -> bool {
        self.free.is_some_and(|(free, _)| free < RESERVE)
    }

    /// Seconds that fit on the disk with the cameras that are on.
    pub fn room(&self) -> Option<u64> {
        let count = self.eyes.len() as u64;
        self.free.filter(|_| count > 0).map(|(free, _)| free.saturating_sub(RESERVE) / (SPEED * count))
    }
}

/// Seconds from the first sample of the take to the first picture, which may lie before it.
pub fn place(picture: Instant, sound: Instant) -> f64 {
    let after = picture.saturating_duration_since(sound).as_secs_f64();
    after - sound.saturating_duration_since(picture).as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_find_their_place() {
        let sound = Instant::now();
        assert!((place(sound + Duration::from_millis(250), sound) - 0.25).abs() < 1e-9);
        assert!((place(sound, sound + Duration::from_millis(40)) + 0.04).abs() < 1e-9);
    }

    #[test]
    fn the_disk_keeps_room_for_the_sound() {
        let mut cameras = Cameras { free: Some((RESERVE + SPEED * 7200, Instant::now())), ..Cameras::default() };
        assert_eq!((cameras.room(), cameras.tight()), (None, false));
        let eye =
            || Eye { id: String::new(), sight: Sight::Broken(Instant::now()), trouble: None, film: None, tries: 0, shown: None };
        cameras.eyes = vec![eye(), eye()];
        assert_eq!(cameras.room(), Some(3600));
        cameras.free = Some((RESERVE - 1, Instant::now()));
        assert!(cameras.tight() && cameras.room() == Some(0));
        // One that doesn't work can't begin a file.
        assert!(!cameras.eyes[0].free() && !cameras.waking());
        // One that is being opened is waited for, unless it has failed before.
        cameras.eyes[0].sight = Sight::Opening(channel().1);
        assert!(cameras.waking());
        cameras.eyes[0].trouble = Some("no".into());
        assert!(!cameras.waking());
    }
}
