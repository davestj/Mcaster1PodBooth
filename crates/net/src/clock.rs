// SPDX-License-Identifier: GPL-3.0-or-later
//! The time of the hostmaster, so that recordings of different computers line up. Asked again and again; the answer that
//! came back fastest is the most exact one.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Answers that are compared. At one every two seconds, old ones leave before the clocks drift apart.
const MOST: usize = 30;

/// Seconds on our own clock. It is set once by the time of day, so that it still fits after the program was started again, and
/// runs evenly from then on.
pub fn seconds(at: Instant) -> f64 {
    static ZERO: OnceLock<(Instant, f64)> = OnceLock::new();
    let (zero, day) =
        *ZERO.get_or_init(|| (Instant::now(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()));
    day + if at >= zero { (at - zero).as_secs_f64() } else { -(zero - at).as_secs_f64() }
}

#[derive(Debug, Default)]
pub struct Clock {
    /// How long the answer took, and what to add to our time.
    answers: VecDeque<(f64, f64)>,
}

impl Clock {
    pub fn answer(&mut self, asked: f64, theirs: f64, now: f64) {
        let took = now - asked;
        if !theirs.is_finite() || !(0.0..5.0).contains(&took) {
            return;
        }
        if self.answers.len() == MOST {
            self.answers.pop_front();
        }
        self.answers.push_back((took, theirs - (asked + took / 2.0)));
    }

    /// The same moment on the clock of the hostmaster.
    pub fn theirs(&self, ours: f64) -> Option<f64> {
        let best = self.answers.iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(ours + best.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fastest_answer_counts() {
        let mut clock = Clock::default();
        assert_eq!(clock.theirs(1.0), None);
        clock.answer(10.0, 110.3, 10.4); // slow, and only one way
        clock.answer(12.0, 112.001, 12.002);
        clock.answer(14.0, f64::NAN, 14.0);
        clock.answer(16.0, 999.0, 15.0);
        assert!((clock.theirs(20.0).unwrap() - 120.0).abs() < 1e-9);
    }
}
