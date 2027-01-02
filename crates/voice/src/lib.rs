// SPDX-License-Identifier: GPL-3.0-or-later
//! Everyone in the show hears everyone else. All voices meet at the hostmaster, who sends each person all but their own, so nobody
//! hears themselves come back. What is recorded doesn't pass through here.
#![forbid(unsafe_code)]

mod echo;
mod stream;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use podbooth_audio::{Mouth, Whisper};
use podbooth_net::Voices;

pub use echo::Echo;
pub use stream::{FRAME, Piece, RATE, SILENCE};
use stream::{Incoming, Outgoing};

const TICK: Duration = Duration::from_millis(10);
/// After the computer slept we don't make up for it.
const LATE: Duration = Duration::from_millis(200);
/// How loud the others are for somebody who is spoken to privately.
const BELOW: f32 = 0.25;
/// How much a gain changes from one sample to the next: 5 ms from one end to the other, so that no button clicks.
const STEP: f32 = 1.0 / 240.0;

/// Somebody, or all, for words that the listeners must not hear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Talk {
    Everyone,
    One(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Orders {
    /// Nobody hears us.
    pub silent: bool,
    /// Who hears us now, behind the scenes.
    pub talk: Option<Talk>,
    /// Who isn't heard by anyone, by the key of their PodBooth.
    pub muted: BTreeSet<String>,
}

/// How a voice arrives.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heard {
    /// Highest sample of the last moments.
    pub level: f32,
    /// Something comes.
    pub there: bool,
    /// What they say is only for us, or for those behind the scenes.
    pub private: bool,
    /// Of 1, the part that gets lost.
    pub lost: f32,
    /// Seconds that it waits for late packets.
    pub delay: f64,
}

/// A gain on its way to another one.
#[derive(Default)]
struct Ramp(f32);

impl Ramp {
    fn lay(&mut self, sound: &Piece, to: f32, out: &mut Piece) {
        for (s, out) in sound.iter().zip(out) {
            self.0 += (to - self.0).clamp(-STEP, STEP);
            *out += s * self.0;
        }
    }
}

/// Several loud voices at once stay below the limit.
fn soft(sound: &mut Piece) {
    const KNEE: f32 = 0.8;
    for s in sound.iter_mut().filter(|s| s.abs() > KNEE) {
        *s = s.signum() * (KNEE + (1.0 - KNEE) * ((s.abs() - KNEE) / (1.0 - KNEE)).tanh());
    }
}

struct Person {
    incoming: Incoming,
    outgoing: Outgoing,
    sound: Piece,
    /// How loud our microphone is for them, and the others.
    ours: Ramp,
    others: Ramp,
    /// How loud they are for everyone else.
    theirs: Ramp,
    level: f32,
}

impl Person {
    fn new() -> Result<Self> {
        let (incoming, outgoing) = (Incoming::new()?, Outgoing::new()?);
        let [ours, others, theirs] = Default::default();
        Ok(Self { incoming, outgoing, sound: SILENCE, ours, others, theirs, level: 0.0 })
    }
}

/// All voices of the show. For a co-host the only other one is the hostmaster, who brings along the rest.
#[derive(Default)]
pub struct Room {
    people: BTreeMap<String, Person>,
}

impl Room {
    /// 10 ms: takes what we say, and returns what we hear.
    pub fn tick(&mut self, voices: &Voices, orders: &Orders, mic: &Piece) -> Piece {
        let here = voices.people();
        self.people.retain(|id, _| here.contains(id));
        for id in here {
            if !self.people.contains_key(&id)
                && let Ok(person) = Person::new()
            {
                self.people.insert(id, person);
            }
        }
        for packet in voices.receive() {
            if let Some(person) = self.people.get_mut(&packet.from) {
                person.incoming.take(packet.session, packet.number, packet.body);
            }
        }
        let mut ear = SILENCE;
        for (id, person) in &mut self.people {
            let sound = person.incoming.play();
            person.sound = SILENCE;
            person.theirs.lay(&sound, if orders.muted.contains(id) { 0.0 } else { 1.0 }, &mut person.sound);
            let peak = sound.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            person.level = peak.max(person.level * 0.94);
            ear.iter_mut().zip(&person.sound).for_each(|(e, s)| *e += s);
        }
        let sounds: Vec<(String, Piece)> = self.people.iter().map(|(id, p)| (id.clone(), p.sound)).collect();
        for (id, person) in &mut self.people {
            let mut rest = SILENCE;
            for (_, sound) in sounds.iter().filter(|(other, _)| other != id) {
                rest.iter_mut().zip(sound).for_each(|(r, s)| *r += s);
            }
            let (heard, private) = match &orders.talk {
                None => (true, false),
                Some(Talk::Everyone) => (true, true),
                Some(Talk::One(to)) => (to == id, to == id),
            };
            let mut out = SILENCE;
            person.ours.lay(mic, if heard && !orders.silent { 1.0 } else { 0.0 }, &mut out);
            person.others.lay(&rest, if private { BELOW } else { 1.0 }, &mut out);
            soft(&mut out);
            voices.send(id, &person.outgoing.pack(&out, private && !orders.silent));
        }
        soft(&mut ear);
        ear
    }

    /// Everyone, by the key of their PodBooth.
    pub fn heard(&self) -> BTreeMap<String, Heard> {
        let one = |p: &Person| {
            let i = &p.incoming;
            Heard { level: p.level, there: i.there(), private: i.private, lost: i.lost, delay: i.delay() }
        };
        self.people.iter().map(|(id, p)| (id.clone(), one(p))).collect()
    }
}

#[derive(Default)]
struct Shared {
    orders: Mutex<Orders>,
    heard: Mutex<BTreeMap<String, Heard>>,
    mouth: Mutex<Option<Mouth>>,
    whisper: Mutex<Option<Whisper>>,
    /// We listen on loudspeakers.
    echo: AtomicBool,
    stop: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the voices going, whatever the window does. Ends when dropped.
pub struct Live {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    pub fn start(voices: Arc<Voices>) -> Self {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let thread = std::thread::spawn(move || {
            let (mut room, mut next) = (Room::default(), Instant::now());
            let mut echo: Option<Echo> = None;
            while !s.stop.load(Relaxed) {
                let mut mic = SILENCE;
                if let Some(mouth) = &mut *lock(&s.mouth) {
                    mouth.read(&mut mic);
                }
                if s.echo.load(Relaxed) {
                    // If it ever fails, the voice itself matters more.
                    if let Ok(clean) = echo.get_or_insert_default().clean(&mic) {
                        mic = clean;
                    }
                } else {
                    echo = None;
                }
                let orders = lock(&s.orders).clone();
                let ear = room.tick(&voices, &orders, &mic);
                if let Some(whisper) = &*lock(&s.whisper) {
                    whisper.say(&ear);
                }
                if let Some(echo) = &mut echo {
                    let _ = echo.plays(&ear);
                }
                *lock(&s.heard) = room.heard();
                next += TICK;
                let now = Instant::now();
                match next.checked_duration_since(now) {
                    Some(rest) => std::thread::sleep(rest),
                    None if now - next > LATE => next = now,
                    None => {}
                }
            }
        });
        Self { shared, thread: Some(thread) }
    }

    pub fn order(&self, orders: Orders) {
        *lock(&self.shared.orders) = orders;
    }

    /// Takes what our loudspeakers play out of what the others hear from us.
    pub fn remove_echo(&self, on: bool) {
        self.shared.echo.store(on, Relaxed);
    }

    /// Our microphone. Without one we only listen.
    pub fn set_mouth(&self, mouth: Option<Mouth>) {
        *lock(&self.shared.mouth) = mouth;
    }

    pub fn set_ear(&self, ear: Option<Whisper>) {
        *lock(&self.shared.whisper) = ear;
    }

    pub fn heard(&self) -> BTreeMap<String, Heard> {
        lock(&self.shared.heard).clone()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
