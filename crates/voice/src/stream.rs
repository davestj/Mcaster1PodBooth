// SPDX-License-Identifier: GPL-3.0-or-later
//! One voice on its way through the network, in pieces of 10 ms.

use std::collections::BTreeMap;

use anyhow::Result;
use opus_pure::{Application, OpusDecoder, OpusEncoder};

pub const RATE: u32 = 48_000;
/// 10 ms.
pub const FRAME: usize = 480;
pub type Piece = [f32; FRAME];
pub const SILENCE: Piece = [0.0; FRAME];

/// Good enough to mistake it for the room next door, and little for any network.
const BITS: i32 = 96_000;
const PACKED: usize = 600;

const SILENT: u8 = 1;
const PRIVATE: u8 = 2;

/// Pieces that wait before the first one is played.
const START: usize = 2;
/// More than this many in reserve all the time, and we come closer to the present.
const RESERVE: usize = 1;
const WATCHED: u32 = 500;
/// Pieces that are made up when nothing comes, getting quieter.
const MADE_UP: u32 = 5;
/// Nothing for so long: begin anew.
const GONE: u32 = 50;
/// So far ahead of what we wait for, there is no use in waiting.
const JUMP: u64 = 50;

/// Packs a voice. Each packet has the piece before as well, so that a single one can get lost.
pub struct Outgoing {
    encoder: OpusEncoder,
    last: Vec<u8>,
}

impl Outgoing {
    pub fn new() -> Result<Self> {
        let mut encoder = OpusEncoder::new(RATE as i32, 1, Application::RestrictedLowDelay)?;
        encoder.bitrate_bps = BITS;
        Ok(Self { encoder, last: Vec::new() })
    }

    /// Silence goes out as well, or the other side would think that we are gone.
    pub fn pack(&mut self, sound: &Piece, private: bool) -> Vec<u8> {
        let private = if private { PRIVATE } else { 0 };
        let mut now = vec![0; PACKED];
        let silent = sound.iter().all(|s| *s == 0.0);
        let length = if silent { 0 } else { self.encoder.encode(sound, FRAME, &mut now).unwrap_or(0) };
        now.truncate(length);
        let mut all = vec![private | if length == 0 { SILENT } else { 0 }];
        all.extend((self.last.len() as u16).to_be_bytes());
        all.extend(&self.last);
        all.extend(&now);
        self.last = now;
        all
    }
}

/// What a packet holds: whether it is private, the piece before, and its own.
fn open(body: &[u8]) -> Option<(bool, &[u8], &[u8])> {
    let (flags, rest) = body.split_first()?;
    let (length, rest) = rest.split_at_checked(2)?;
    let length = u16::from_be_bytes(length.try_into().ok()?);
    let (before, now) = rest.split_at_checked(usize::from(length))?;
    Some((flags & PRIVATE != 0, before, if flags & SILENT != 0 { &[] } else { now }))
}

/// Puts a voice together again, and waits just long enough for packets that come late.
pub struct Incoming {
    decoder: OpusDecoder,
    session: u32,
    waiting: BTreeMap<u64, Vec<u8>>,
    next: Option<u64>,
    /// Pieces in a row for which nothing was there.
    missing: u32,
    /// The smallest reserve lately, and over how many pieces.
    lowest: usize,
    watched: u32,
    /// Of 1, the part that got lost lately.
    pub lost: f32,
    pub private: bool,
}

impl Incoming {
    pub fn new() -> Result<Self> {
        Ok(Self {
            decoder: OpusDecoder::new(RATE as i32, 1)?,
            session: 0,
            waiting: BTreeMap::new(),
            next: None,
            missing: 0,
            lowest: usize::MAX,
            watched: 0,
            lost: 0.0,
            private: false,
        })
    }

    pub fn take(&mut self, session: u32, number: u64, body: Vec<u8>) {
        if session != self.session {
            self.session = session;
            self.restart();
        }
        if self.next.is_none_or(|next| number >= next) && self.waiting.len() < 200 {
            self.waiting.insert(number, body);
        }
    }

    fn restart(&mut self) {
        self.waiting.clear();
        (self.next, self.missing, self.private) = (None, 0, false);
        (self.lowest, self.watched) = (usize::MAX, 0);
    }

    fn decode(&mut self, packed: &[u8], out: &mut Piece) {
        if packed.is_empty() {
            return out.fill(0.0);
        }
        if !matches!(self.decoder.decode(packed, FRAME, out), Ok(FRAME)) {
            out.fill(0.0);
        }
        out.iter_mut().for_each(|s| *s = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 });
    }

    /// Carries on with the last sound for a moment.
    fn make_up(&mut self, out: &mut Piece) {
        self.missing += 1;
        if self.missing > MADE_UP || !matches!(self.decoder.decode(&[], FRAME, out), Ok(FRAME)) {
            return out.fill(0.0);
        }
        let (from, to) = [self.missing - 1, self.missing].map(|n| 1.0 - n as f32 / MADE_UP as f32).into();
        for (i, s) in out.iter_mut().enumerate() {
            let gain = from + (to - from) * i as f32 / FRAME as f32;
            *s = if s.is_finite() { (*s * gain).clamp(-1.0, 1.0) } else { 0.0 };
        }
    }

    /// The next 10 ms.
    pub fn play(&mut self) -> Piece {
        let mut out = SILENCE;
        let next = match self.next {
            Some(next) => next,
            None if self.waiting.len() < START => return out,
            None => self.waiting.first_key_value().map_or(0, |(n, _)| *n),
        };
        self.waiting = self.waiting.split_off(&next);
        let Some(first) = self.waiting.first_key_value().map(|(n, _)| *n) else {
            // Nothing at all. We wait for this one, so from now on there is more time for late ones.
            self.make_up(&mut out);
            self.next = (self.missing < GONE).then_some(next);
            (self.lowest, self.watched) = (usize::MAX, 0);
            return out;
        };
        let next = if first > next + JUMP { first } else { next };
        self.step(next, &mut out);
        self.next = Some(next + 1);

        self.lowest = self.lowest.min(self.waiting.len());
        self.watched += 1;
        // Best in a pause, where nobody notices. But not never, if somebody doesn't pause.
        let pause = out.iter().all(|s| s.abs() < 0.01) || self.watched >= 3 * WATCHED;
        if self.watched >= WATCHED && (pause || self.lowest <= RESERVE) {
            if self.lowest > RESERVE {
                // Two pieces in the time of one, the first fading into the second.
                let mut second = SILENCE;
                self.step(next + 1, &mut second);
                self.next = Some(next + 2);
                for (i, (a, b)) in out.iter_mut().zip(second).enumerate() {
                    let part = i as f32 / FRAME as f32;
                    *a = *a * (1.0 - part) + b * part;
                }
            }
            (self.lowest, self.watched) = (usize::MAX, 0);
        }
        out
    }

    fn step(&mut self, number: u64, out: &mut Piece) {
        let own = self.waiting.remove(&number);
        self.lost += (f32::from(own.is_none()) - self.lost) * 0.005;
        if let Some((private, _, now)) = own.as_deref().and_then(open) {
            (self.missing, self.private) = (0, private);
            return self.decode(now, out);
        }
        let after = self.waiting.get(&(number + 1)).cloned();
        match after.as_deref().and_then(open) {
            Some((_, before, _)) => {
                self.missing = 0;
                self.decode(before, out);
            }
            None => self.make_up(out),
        }
    }

    /// Seconds that it waits here.
    pub fn delay(&self) -> f64 {
        (self.waiting.len() + 1) as f64 * 0.01
    }

    /// Something came lately.
    pub fn there(&self) -> bool {
        self.next.is_some()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn tone(piece: u64) -> Piece {
        std::array::from_fn(|i| {
            ((piece as f64 * FRAME as f64 + i as f64) * 440.0 / f64::from(RATE) * std::f64::consts::TAU).sin() as f32 * 0.4
        })
    }

    fn loud(piece: &Piece) -> f32 {
        (piece.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt()
    }

    /// How far a steady tone is from a pure sine, as in the test of the headphones.
    fn rough(sound: &[f32]) -> f32 {
        let turn = 2.0 * (440.0 / f64::from(RATE) * std::f64::consts::TAU).cos() as f32;
        sound.windows(3).fold(0.0, |m, w| m.max((w[0] + w[2] - turn * w[1]).abs()))
    }

    /// Every packet takes its own time, and some never come.
    fn travel(pieces: u64, delay: impl Fn(u64) -> Option<u64>) -> (Vec<Piece>, Incoming) {
        let (mut out, mut inc) = (Outgoing::new().unwrap(), Incoming::new().unwrap());
        let (mut way, mut heard) = (Vec::new(), Vec::new());
        for now in 0..pieces {
            let body = out.pack(&tone(now), false);
            way.extend(delay(now).map(|d| (now + d, now, body)));
            way.retain_mut(|(at, number, body)| {
                let here = *at <= now;
                if here {
                    inc.take(7, *number + 1, std::mem::take(body));
                }
                !here
            });
            heard.push(inc.play());
        }
        (heard, inc)
    }

    #[test]
    fn a_good_network_is_quick_and_clean() {
        let (heard, inc) = travel(600, |_| Some(0));
        assert!(heard[10..].iter().all(|p| (loud(p) - 0.283).abs() < 0.02));
        assert!(rough(&heard[10..400].concat()) < 0.02, "{}", rough(&heard[10..400].concat()));
        assert!(inc.delay() <= 0.03 && inc.lost < 0.001, "{} {}", inc.delay(), inc.lost);
    }

    #[test]
    fn single_losses_are_not_heard() {
        let (heard, inc) = travel(600, |n| (n % 10 != 3).then_some(0));
        let all = heard[10..400].concat();
        // The decoder needs its pieces in order, and gets them from the packet after.
        assert!(rough(&all) < 0.02, "{}", rough(&all));
        assert!((0.05..0.15).contains(&inc.lost), "{}", inc.lost);
    }

    #[test]
    fn it_waits_longer_when_packets_come_late_and_then_catches_up() {
        // Up to 60 ms late for the first ten seconds.
        let (heard, inc) = travel(12_000, |n| Some(if n < 1000 { n * 7 % 6 } else { 0 }));
        let quiet = |p: &[Piece]| p.iter().filter(|p| loud(p) < 0.2).count();
        assert!(quiet(&heard[200..1000]) <= 2, "{}", quiet(&heard[200..1000]));
        // A tone never pauses, so it is heard when we come closer: once for each piece, and never as a hole.
        assert!(quiet(&heard[1100..]) <= 6, "{}", quiet(&heard[1100..]));
        assert!(heard[1100..].iter().all(|p| loud(p) > 0.05));
        assert!(inc.delay() <= 0.03, "{}", inc.delay());
    }

    #[test]
    fn silence_ends_and_begins_and_nonsense_does_no_harm() {
        let (mut out, mut inc) = (Outgoing::new().unwrap(), Incoming::new().unwrap());
        for n in 0..20 {
            inc.take(1, n + 1, out.pack(&SILENCE, true));
            assert_eq!(inc.play(), SILENCE);
        }
        assert!(inc.private && inc.there());
        for n in 20..40 {
            inc.take(1, n + 1, out.pack(&tone(n), false));
            inc.play();
        }
        assert!(!inc.private && loud(&inc.play()) > 0.2);
        // Nobody there any more.
        let rest: Vec<_> = (0..60).map(|_| inc.play()).collect();
        assert!(rest[10..].iter().all(|p| *p == SILENCE) && !inc.there());
        let mut r = 99u64;
        for n in 0..20_000 {
            let body = (0..r % 400).map(|i| (r >> (i % 50)) as u8 ^ i as u8).collect();
            r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            inc.take(2, n + r % 9, body);
            assert!(inc.play().iter().all(|s| s.abs() <= 1.0));
        }
        // And then it works again, with a new connection.
        for n in 0..30 {
            inc.take(3, n + 1, out.pack(&tone(n), false));
            inc.play();
        }
        assert!(loud(&inc.play()) > 0.2);
    }
}
