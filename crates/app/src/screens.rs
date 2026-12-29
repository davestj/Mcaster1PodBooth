// SPDX-License-Identifier: GPL-3.0-or-later
//! The films of a take in Edit, one picture for each camera, all at the white line.

use std::path::Path;

use eframe::egui::TextureHandle;
use podbooth_core::Take;

/// How long after its end a film still shows its last picture.
const LINGER: f64 = 0.2;

pub struct Part {
    at: f64,
    /// Where it ends, if that is known.
    end: f64,
    film: podbooth_camera::Film,
}

/// What one camera recorded.
pub struct Screen {
    pub camera: String,
    pub name: String,
    parts: Vec<Part>,
    /// The part and the number of the picture that is shown.
    pub shown: Option<(TextureHandle, usize, u64)>,
}

/// None of it can be seen where the system has no video for us.
pub fn open(folder: &Path, take: &Take) -> Vec<Screen> {
    let one = |(camera, name): (String, String)| {
        let films: Vec<_> = take.films.iter().filter(|f| f.camera == camera).collect();
        let parts = films.iter().enumerate().map(|(i, f)| {
            // After a crash the length isn't known. It can't be longer than up to the next one.
            let next = films.get(i + 1).map_or(f64::INFINITY, |n| n.at);
            let end = if f.seconds > 0.0 { (f.at + f.seconds + LINGER).min(next) } else { next };
            Part { at: f.at, end, film: podbooth_camera::Film::open(&folder.join(&f.file)) }
        });
        Screen { parts: parts.collect(), camera, name, shown: None }
    };
    take.cameras().into_iter().map(one).collect()
}

impl Screen {
    /// The part that has this second of the take, or none while the camera was off.
    fn part(&self, at: f64) -> Option<usize> {
        self.parts.iter().position(|p| (p.at - LINGER..p.end).contains(&at))
    }

    pub fn there(&self, at: f64) -> bool {
        self.part(at).is_some()
    }

    pub fn go(&self, at: f64) {
        if let Some(part) = self.part(at).and_then(|i| self.parts.get(i)) {
            part.film.go((at - part.at).max(0.0));
        }
    }

    /// The picture for this second, and which part it is from.
    pub fn picture(&self, at: f64) -> Option<(usize, std::sync::Arc<podbooth_camera::Picture>)> {
        let i = self.part(at)?;
        self.parts[i].film.picture().map(|(_, p)| (i, p))
    }

    pub fn problem(&self, at: f64) -> Option<String> {
        self.part(at).and_then(|i| self.parts[i].film.problem())
    }

    /// The picture that belongs here is still on its way.
    pub fn waits(&self, at: f64) -> bool {
        let Some(part) = self.part(at).map(|i| &self.parts[i]) else { return false };
        let there = part.film.picture().is_some_and(|(t, _)| (t - (at - part.at).max(0.0)).abs() < 0.06);
        !there && part.film.problem().is_none() && at < part.end - LINGER
    }
}
