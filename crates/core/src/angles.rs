// SPDX-License-Identifier: GPL-3.0-or-later
//! Which camera viewers see, and when.

use serde::{Deserialize, Serialize};

use crate::Take;

/// Instead of the id of a camera: all of them together.
pub const EVERYONE: &str = "*";
/// So many fit into one picture.
const TOGETHER: usize = 4;

/// From this second of the take on, this camera is seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Angle {
    pub at: f64,
    pub camera: String,
}

/// A part of the take, and the film that is seen in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub from: f64,
    pub to: f64,
    /// Which of [`Take::films`]. Several are seen together.
    pub films: Vec<usize>,
}

/// A name in the finished video, in its seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub from: f64,
    pub to: f64,
    pub name: String,
    /// Which of how many that are seen together.
    pub place: (usize, usize),
}

/// How long a name stays, and until it is shown again.
const STAYS: f64 = 5.0;
const AGAIN: f64 = 300.0;
/// Nobody can read it in less.
const READABLE: f64 = 2.0;

/// Names for those who appear: `seen` has from when to when who is in the picture.
pub fn captions(seen: &[(f64, f64, Vec<String>)]) -> Vec<Caption> {
    // A cut within one camera doesn't make a new appearance.
    let mut runs: Vec<(f64, f64, &Vec<String>)> = Vec::new();
    for (from, to, names) in seen {
        match runs.last_mut().filter(|r| r.2 == names && from - r.1 < 0.01) {
            Some(run) => run.1 = *to,
            None => runs.push((*from, *to, names)),
        }
    }
    let mut all: Vec<Caption> = Vec::new();
    for (from, to, names) in runs {
        // Not in the same moment as the picture, which would be too much at once.
        let from = from + 0.4;
        let to = to.min(from + STAYS);
        for (i, name) in names.iter().enumerate() {
            let last = all.iter().rev().find(|c| c.name == *name);
            if to - from >= READABLE && last.is_none_or(|c| from - c.to > AGAIN) {
                all.push(Caption { from, to, name: name.clone(), place: (i, names.len()) });
            }
        }
    }
    all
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

    /// From where to where a film goes, in seconds of the take. After a crash its length isn't known, but it ends before
    /// the next one of that camera.
    fn reach(&self, film: usize) -> (f64, f64) {
        let f = &self.films[film];
        let next = self.films[film + 1..].iter().find(|n| n.camera == f.camera).map_or(f64::INFINITY, |n| n.at);
        (f.at, if f.seconds > 0.0 { (f.at + f.seconds).min(next) } else { next })
    }

    /// What viewers see, without what was cut. While the chosen camera was off, another one is seen, and nothing if
    /// there is none.
    pub fn scenes(&self) -> Vec<Scene> {
        let reach: Vec<_> = (0..self.films.len()).map(|i| self.reach(i)).collect();
        let mut scenes: Vec<Scene> = Vec::new();
        for (from, to) in self.pieces() {
            let mut edges = vec![from, to];
            let inner = self.angles.iter().map(|a| a.at).chain(reach.iter().flat_map(|(a, b)| [*a, *b]));
            edges.extend(inner.filter(|e| *e > from && *e < to));
            edges.sort_by(f64::total_cmp);
            for edge in edges.windows(2) {
                let (a, b) = (edge[0], edge[1]);
                let middle = (a + b) / 2.0;
                let there = |i: &usize| (reach[*i].0..reach[*i].1).contains(&middle);
                let seen = self.seen(middle);
                let mut films: Vec<usize> = (0..self.films.len()).filter(there).collect();
                if seen == Some(EVERYONE) {
                    // In the order of the pictures in Edit.
                    let order = self.cameras();
                    films.sort_by_key(|i| order.iter().position(|(id, _)| *id == self.films[*i].camera));
                    films.truncate(TOGETHER);
                } else {
                    let chosen = films.iter().find(|i| seen == Some(self.films[**i].camera.as_str())).or(films.first());
                    films = chosen.copied().into_iter().collect();
                }
                if films.is_empty() {
                    continue;
                }
                match scenes.last_mut().filter(|s| s.films == films && s.to == a) {
                    Some(last) => last.to = b,
                    None => scenes.push(Scene { from: a, to: b, films }),
                }
            }
        }
        scenes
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
        let track = |name: &str| Track { name: name.into(), file: String::new(), voice: Voice::default(), from: None };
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
    fn scenes_leave_out_cuts_and_cameras_that_were_off() {
        let mut take = Take { rate: 100, frames: 3000, ..take() };
        // The guest's camera was off from 12 to 14 s, and its second file ended in a crash.
        let places = [(-0.1, 30.2), (0.0, 12.0), (14.0, 0.0)];
        take.films.iter_mut().zip(places).for_each(|(f, (at, seconds))| (f.at, f.seconds) = (at, seconds));
        take.look_at(10.0, "b");
        take.look_at(20.0, "a");
        assert!(take.cut((5.0, 8.0)));
        let scenes: Vec<_> = take.scenes().iter().map(|s| (s.from, s.to, s.films[0])).collect();
        assert_eq!(scenes, [(0.0, 5.0, 0), (8.0, 10.0, 0), (10.0, 12.0, 1), (12.0, 14.0, 0), (14.0, 20.0, 2), (20.0, 30.0, 0)]);
        // Together, whoever is there.
        take.look_at(9.0, EVERYONE);
        let scenes: Vec<_> = take.scenes().into_iter().map(|s| (s.from, s.films)).collect();
        assert_eq!(scenes[1..4], [(8.0, vec![0]), (9.0, vec![0, 1]), (10.0, vec![1])]);
    }

    #[test]
    fn names_appear_once_in_a_while() {
        let one = |n: &str| vec![n.to_owned()];
        let both = vec!["A".to_owned(), "B".to_owned()];
        let seen = [
            (3.0, 4.0, one("A")),
            // A cut, and the same camera goes on.
            (4.0, 20.0, one("A")),
            (20.0, 21.0, one("B")),
            (21.0, 40.0, one("A")),
            (40.0, 50.0, both),
            (50.0, 400.0, one("A")),
            (400.0, 403.0, one("B")),
        ];
        let all: Vec<_> = captions(&seen).into_iter().map(|c| (c.from, c.to, c.name, c.place)).collect();
        // B was seen too briefly at first, then it was read not long ago.
        let wanted = [(3.4, 8.4, "A", (0, 1)), (40.4, 45.4, "B", (1, 2)), (400.4, 403.0, "B", (0, 1))];
        assert_eq!(all, wanted.map(|(a, b, n, p)| (a, b, n.to_owned(), p)));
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
