// SPDX-License-Identifier: GPL-3.0-or-later
//! Looking at a film: tell it a moment, and the picture of that moment follows. A thread reads the file, so the window
//! never waits.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::Picture;
use crate::file::{File, Pictures};

/// Up to so many seconds ahead we read on. Farther away, starting there is faster.
const AHEAD: f64 = 1.0;

#[derive(Default)]
struct State {
    /// Second of the film that is wanted.
    wanted: f64,
    /// The newest picture and its second.
    picture: Option<(f64, Arc<Picture>)>,
    problem: Option<String>,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    news: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Film(Arc<Shared>);

impl Film {
    /// Returns at once. The first picture follows.
    pub fn open(path: &Path) -> Self {
        let shared = Arc::new(Shared::default());
        let (s, path) = (shared.clone(), path.to_owned());
        std::thread::spawn(move || {
            if let Err(e) = follow(&path, &s) {
                s.lock().problem = Some(e);
            }
        });
        Self(shared)
    }

    pub fn go(&self, seconds: f64) {
        let mut state = self.0.lock();
        if state.wanted != seconds {
            state.wanted = seconds;
            self.0.news.notify_one();
        }
    }

    /// The picture nearest to what was wanted so far, with its second.
    pub fn picture(&self) -> Option<(f64, Arc<Picture>)> {
        self.0.lock().picture.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.0.lock().problem.clone()
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.news.notify_one();
    }
}

fn follow(path: &Path, shared: &Shared) -> Result<(), String> {
    let file = File::open(path)?;
    let mut reading: Option<Pictures> = None;
    // Second of the last picture that was read, and what was wanted when the file ended there.
    let (mut at, mut ended) = (f64::NEG_INFINITY, false);
    let mut number = 0;
    let mut done = None;
    loop {
        let wanted = {
            let mut state = shared.lock();
            while !state.stop && done == Some(state.wanted) {
                state = shared.news.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            if state.stop {
                return Ok(());
            }
            state.wanted
        };
        // The last picture may be a little ahead of what is wanted.
        let after = wanted >= at - 1.0 / 20.0;
        if reading.is_none() || !after || !ended && wanted > at + AHEAD {
            (reading, at, ended) = (Some(file.pictures(wanted)?), f64::NEG_INFINITY, false);
        }
        // Up to the last one that isn't later than wanted. We only know that from the next one, so half a picture of
        // 30 a second decides.
        while let Some(pictures) = reading.as_mut().filter(|_| !ended && at < wanted - 1.0 / 60.0) {
            match pictures.next(|t| t >= wanted - 1.0 / 20.0)? {
                Some((t, picture)) => {
                    at = t;
                    if let Some(mut picture) = picture {
                        number += 1;
                        picture.number = number;
                        shared.lock().picture = Some((t, Arc::new(picture)));
                    }
                }
                None => ended = true,
            }
        }
        done = Some(wanted);
    }
}
