// SPDX-License-Identifier: GPL-3.0-or-later
//! Jumps around in a video file and plays a part of it, and tells how far the pictures are off: `watch <file>`.

use std::time::{Duration, Instant};

use podbooth_camera::Film;

fn wait(film: &Film, wanted: f64) -> Option<(f64, Duration)> {
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(3) {
        if let Some((at, _)) = film.picture().filter(|(at, _)| (at - wanted).abs() < 0.05) {
            return Some((at, begun.elapsed()));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn main() {
    let Some(path) = std::env::args().nth(1) else { return println!("which file?") };
    let film = Film::open(path.as_ref());
    for wanted in [0.0, 5.0, 2.51, 9.99, 0.4, 0.5, 7.77] {
        film.go(wanted);
        match wait(&film, wanted) {
            Some((at, time)) => println!("{wanted:5.2} s: picture of {at:.3} after {:.0} ms", time.as_secs_f64() * 1000.0),
            None => println!("{wanted:5.2} s: no picture. {:?}", film.problem()),
        }
    }
    film.go(1.0);
    wait(&film, 1.0);
    let begun = Instant::now();
    let (mut worst, mut seen, mut last) = (0.0f64, 0, 0);
    while begun.elapsed() < Duration::from_secs(6) {
        let now = 1.0 + begun.elapsed().as_secs_f64();
        film.go(now);
        std::thread::sleep(Duration::from_millis(8));
        if let Some((at, picture)) = film.picture() {
            worst = worst.max((at - now).abs());
            seen += u32::from(picture.number != last);
            last = picture.number;
        }
    }
    println!("playing 6 s: {seen} pictures, at most {:.0} ms off", worst * 1000.0);
}
