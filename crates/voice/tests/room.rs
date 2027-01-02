// SPDX-License-Identifier: GPL-3.0-or-later
//! A show of three on this computer. Everyone hums their own note, and we listen for who is heard where.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use podbooth_net::{Net, Role};
use podbooth_voice::{FRAME, Orders, Piece, RATE, Room, Talk};

const NOTES: [f64; 3] = [500.0, 800.0, 1300.0];

struct Booth {
    net: Net,
    room: Room,
    orders: Orders,
    folder: PathBuf,
}

impl Drop for Booth {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn booth(name: &str, role: Role) -> Booth {
    let folder = std::env::temp_dir().join(format!("podbooth-voice-{}-{name}", std::process::id()));
    let mut net = Net::new(&folder, true);
    net.set(|c| (c.on, c.name, c.role, c.voice) = (true, name.to_owned(), role, true));
    assert_eq!(net.problem, None);
    Booth { net, room: Room::default(), orders: Orders::default(), folder }
}

fn until(what: &str, mut look: impl FnMut() -> bool) {
    let start = Instant::now();
    while !look() {
        assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// How loud a note is in a sound.
fn note(sound: &[f32], hertz: f64) -> f64 {
    let turn = |i: usize| i as f64 * hertz / f64::from(RATE) * std::f64::consts::TAU;
    let (a, b) = sound
        .iter()
        .enumerate()
        .fold((0.0, 0.0), |(a, b), (i, s)| (a + f64::from(*s) * turn(i).cos(), b + f64::from(*s) * turn(i).sin()));
    (a * a + b * b).sqrt() * 2.0 / sound.len() as f64
}

/// Lets everyone hum for a while. Returns how loud each note is in each ear, at the end.
fn hum(all: &mut [Booth; 3], clock: &mut usize) -> [[f64; 3]; 3] {
    let mut ears: [Vec<f32>; 3] = Default::default();
    let mut next = Instant::now();
    for tick in 0..80 {
        for (i, b) in all.iter_mut().enumerate() {
            let mic: Piece = std::array::from_fn(|s| {
                (((*clock + s) as f64) * NOTES[i] / f64::from(RATE) * std::f64::consts::TAU).sin() as f32 * 0.2
            });
            let ear = b.room.tick(&b.net.voices().unwrap(), &b.orders, &mic);
            if tick >= 50 {
                ears[i].extend(ear);
            }
        }
        *clock += FRAME;
        next += Duration::from_millis(10);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    ears.map(|ear| NOTES.map(|hertz| note(&ear, hertz)))
}

#[test]
fn everyone_hears_everyone_but_themselves() {
    let mut all = [booth("host", Role::Hostmaster), booth("alex", Role::Cohost), booth("lee", Role::Cohost)];
    for i in [1, 2] {
        let port = all[i].net.port().unwrap();
        all[0].net.connect_to(&format!("127.0.0.1:{port}")).unwrap();
        until("both ask", || all[0].net.pairing().is_some() && all[i].net.pairing().is_some());
        all[0].net.answer(true);
        all[i].net.answer(true);
        until("the voice is on", || all[0].net.voices().unwrap().people().len() == i);
        until("there too", || !all[i].net.voices().unwrap().people().is_empty());
    }
    let alex = all[0].net.booths().into_iter().find(|b| b.name == "alex").unwrap().id;
    let mut clock = 0;
    let check = |what: &str, ears: [[f64; 3]; 3], want: [[f64; 3]; 3]| {
        for (who, (ear, want)) in ears.iter().zip(want).enumerate() {
            for (from, (is, should)) in ear.iter().zip(want).enumerate() {
                assert!((is - should * 0.2).abs() < 0.02, "{what}: {from} in the ear of {who}: {is:.3}, not {:.3}", should * 0.2);
            }
        }
    };
    check("all", hum(&mut all, &mut clock), [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0]]);

    // A word in the ear of Alex: Lee doesn't hear it, and for Alex the others are quieter.
    all[0].orders.talk = Some(Talk::One(alex.clone()));
    check("in one ear", hum(&mut all, &mut clock), [[0.0, 1.0, 1.0], [1.0, 0.0, 0.25], [0.0, 1.0, 0.0]]);
    let private = |b: &Booth| b.room.heard().values().next().unwrap().private;
    assert!(private(&all[1]) && !private(&all[2]));

    // Muted by the hostmaster, and the cough button of Lee.
    all[0].orders = Orders { muted: BTreeSet::from([alex]), ..Orders::default() };
    all[2].orders.silent = true;
    check("muted", hum(&mut all, &mut clock), [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    all[0].orders = Orders::default();
    all[2].orders = Orders::default();

    // Alex doesn't want to any more: nothing comes from there, and nothing goes there.
    all[1].net.set_voice(false);
    until("it is off", || all[0].net.voices().unwrap().people().len() == 1 && all[1].net.voices().unwrap().people().is_empty());
    check("without Alex", hum(&mut all, &mut clock), [[0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    all[1].net.set_voice(true);
    until("it is on again", || {
        all[0].net.voices().unwrap().people().len() == 2 && !all[1].net.voices().unwrap().people().is_empty()
    });
    check("all again", hum(&mut all, &mut clock), [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0]]);
}
