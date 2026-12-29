// SPDX-License-Identifier: GPL-3.0-or-later
//! Which camera viewers see, and when.

use serde::{Deserialize, Serialize};

use crate::Take;

/// From this second of the take on, this camera is seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Angle {
    pub at: f64,
    pub camera: String,
}

/// Seconds that a camera stays at least, when we choose.
const SHORTEST: f64 = 2.5;
/// Seconds that are looked at together to tell who talks.
const WINDOW: f64 = 0.25;
/// How much louder someone has to be than the one who is seen.
const LOUDER: f32 = 1.6;
/// Below this part of the loudest moment, nobody talks.
const QUIET: f32 = 0.08;

impl Take {
    /// The id of each camera and whom it shows, in the order in which they were first used.
    pub fn cameras(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = Vec::new();
        for film in &self.films {
            if all.iter().all(|(id, _)| *id != film.camera) {
                all.push((film.camera.clone(), film.name.clone()));
            }
        }
        all
    }

    pub fn angles(&self) -> &[Angle] {
        &self.angles
    }

    /// The camera that is seen at this second: the first one, until another is chosen.
    pub fn seen(&self, at: f64) -> Option<&str> {
        let chosen = self.angles.iter().rev().find(|a| a.at <= at).map(|a| a.camera.as_str());
        chosen.or(self.films.first().map(|f| f.camera.as_str()))
    }

    /// Shows a camera from here to the next change.
    pub fn look_at(&mut self, at: f64, camera: &str) {
        self.angles.retain(|a| (a.at - at).abs() > 0.05);
        // Within a moment of the start, it's meant from the start.
        let at = if at < 0.2 { 0.0 } else { at };
        self.angles.push(Angle { at, camera: camera.to_owned() });
        self.tidy_angles();
    }

    /// Only one camera again.
    pub fn forget_angles(&mut self) {
        self.angles.clear();
    }

    fn tidy_angles(&mut self) {
        self.angles.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut seen = self.films.first().map(|f| f.camera.clone());
        self.angles.retain(|a| {
            let change = seen.as_ref() != Some(&a.camera);
            seen = Some(a.camera.clone());
            change
        });
    }

    /// Shows who talks. A camera belongs to the microphone of the same name. `outlines` has the loudness of each track,
    /// `detail` values for each second. False if no two people have both.
    pub fn follow_voices(&mut self, outlines: &[Vec<f32>], detail: f64) -> bool {
        let cameras = self.cameras();
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let people: Vec<(&str, &Vec<f32>)> = self
            .tracks
            .iter()
            .zip(outlines)
            .filter(|(t, _)| !t.voice.mute)
            .filter_map(|(t, o)| Some((cameras.iter().find(|(_, name)| same(name, &t.name))?.0.as_str(), o)))
            .collect();
        if people.len() < 2 {
            return false;
        }
        let bars = (WINDOW * detail).max(1.0) as usize;
        // Microphones may be set differently, so each is measured by its own loudest moment.
        let most: Vec<f32> = people.iter().map(|(_, o)| o.iter().fold(0.01, |m: f32, v| m.max(*v))).collect();
        let length = people.iter().map(|(_, o)| o.len()).max().unwrap_or(0);
        let loud = |person: usize, window: usize| {
            let part = people[person].1.iter().skip(window * bars).take(bars);
            part.sum::<f32>() / bars as f32 / most[person]
        };
        let mut angles: Vec<Angle> = Vec::new();
        for window in 0..length.div_ceil(bars) {
            let at = window as f64 * bars as f64 / detail;
            // Together with the next window, so that a cough doesn't count.
            let now: Vec<f32> = (0..people.len()).map(|p| (loud(p, window) + loud(p, window + 1)) / 2.0).collect();
            let Some(first) = (0..people.len()).max_by(|a, b| now[*a].total_cmp(&now[*b])) else { continue };
            let last = angles.last().and_then(|a| people.iter().position(|(c, _)| *c == a.camera));
            let change = match last {
                None => now[first] > QUIET,
                Some(last) => {
                    let since = angles.last().map_or(0.0, |a| a.at);
                    first != last && now[first] > QUIET && now[first] > now[last] * LOUDER && at - since >= SHORTEST
                }
            };
            if change {
                // Whoever talks first is seen from the start.
                let at = if angles.is_empty() { 0.0 } else { at };
                angles.push(Angle { at, camera: people[first].0.to_owned() });
            }
        }
        self.angles = angles;
        self.tidy_angles();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Film, Track, Voice};

    fn take() -> Take {
        let track = |name: &str| Track { name: name.into(), file: String::new(), voice: Voice::default() };
        let film = |name: &str, camera: &str| Film { name: name.into(), camera: camera.into(), ..Film::default() };
        // The camera of the guest was interrupted once.
        let films = vec![film("host", "a"), film("Guest", "b"), film("Guest", "b")];
        Take { tracks: vec![track("Host"), track("Guest")], films, ..Take::default() }
    }

    fn list(take: &Take) -> Vec<(f64, &str)> {
        take.angles().iter().map(|a| (a.at, a.camera.as_str())).collect()
    }

    #[test]
    fn a_click_changes_the_camera_up_to_the_next_change() {
        let mut take = take();
        assert_eq!((take.cameras().len(), take.seen(3.0)), (2, Some("a")));
        take.look_at(10.0, "b");
        take.look_at(20.0, "a");
        assert_eq!([9.9, 10.0, 19.0, 25.0].map(|t| take.seen(t).unwrap()), ["a", "b", "b", "a"]);
        // The same one again changes nothing, and undoing a part leaves no trace.
        take.look_at(15.0, "b");
        assert_eq!(list(&take), [(10.0, "b"), (20.0, "a")]);
        take.look_at(10.02, "a");
        assert_eq!(list(&take), []);
        take.look_at(0.1, "b");
        assert_eq!(list(&take), [(0.0, "b")]);
    }

    #[test]
    fn who_talks_is_seen() {
        let mut take = take();
        // 100 values a second. The guest is quieter, coughs at 5 s, talks from 10 s, and the host from 20 s.
        let voice = |parts: &[(usize, usize)], loud: f32| -> Vec<f32> {
            (0..3000).map(|i| if parts.iter().any(|(a, b)| (*a..*b).contains(&i)) { loud } else { 0.002 }).collect()
        };
        let outlines = [voice(&[(100, 1000), (2000, 2900)], 0.8), voice(&[(500, 520), (1000, 2000)], 0.2)];
        assert!(take.follow_voices(&outlines, 100.0));
        let angles = list(&take);
        assert_eq!(angles.iter().map(|a| a.1).collect::<Vec<_>>(), ["b", "a"], "{angles:?}");
        assert!((angles[0].0 - 10.0).abs() <= 0.5 && (angles[1].0 - 20.0).abs() <= 0.5, "{angles:?}");
        take.tracks[1].name = "Somebody".into();
        assert!(!take.follow_voices(&outlines, 100.0), "nobody knows whom that camera shows");
    }
}
